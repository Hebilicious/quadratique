use super::engine::{Cells, execute, text_param};
use super::error::{Kind, StoreError};
use super::json::{canonical, canonical_opt};
use super::types::{
    ImportedLink, IssueCreated, IssueFields, KeyOwner, NewIssue, Project, ProjectChanges, Workflow,
};
use super::view::View;
use doltlite::Value;
use std::collections::BTreeSet;
use std::ops::Deref;

pub struct Tx<'c> {
    view: View<'c>,
    now: String,
    next_seq: i64,
    created: BTreeSet<i64>,
    revised: BTreeSet<i64>,
    reason: Option<String>,
}

impl<'c> Deref for Tx<'c> {
    type Target = View<'c>;

    fn deref(&self) -> &View<'c> {
        &self.view
    }
}

impl<'c> Tx<'c> {
    pub(crate) fn new(view: View<'c>, now: String, next_seq: i64) -> Tx<'c> {
        Tx {
            view,
            now,
            next_seq,
            created: BTreeSet::new(),
            revised: BTreeSet::new(),
            reason: None,
        }
    }

    pub(crate) fn next_seq(&self) -> i64 {
        self.next_seq
    }

    /// Replaces the reason of the call for this write's commit, once the write has read what
    /// decides it.
    pub fn set_reason(&mut self, reason: String) {
        self.reason = Some(reason);
    }

    pub fn now(&self) -> &str {
        &self.now
    }

    fn execute(&self, sql: &str, params: &[Value]) -> Result<usize, StoreError> {
        execute(self.view.connection, sql, params)
    }

    pub fn flush_revisions(&mut self) -> Result<(), StoreError> {
        for id in self.revised.difference(&self.created) {
            self.execute(
                "UPDATE issues SET revision = revision + 1, updated_at = ? WHERE id = ?",
                &[self.now.as_str().into(), (*id).into()],
            )?;
        }
        self.revised.clear();
        Ok(())
    }

    /// Ends the write: the reason it set, if any.
    pub(crate) fn finish(mut self) -> Result<Option<String>, StoreError> {
        self.flush_revisions()?;
        Ok(self.reason)
    }

    pub fn create_project(&mut self, project: &Project) -> Result<(), StoreError> {
        self.create_project_taking_key(project, false).map(|_| ())
    }

    pub fn create_project_taking_key(
        &mut self,
        project: &Project,
        take_key: bool,
    ) -> Result<Option<String>, StoreError> {
        if let Some(repository) = &project.repository {
            self.refuse_bound_repository(None, repository)?;
        }
        let taken_from = self.take_or_reserve_key(&project.key, None, take_key)?;
        let mut params = vec![
            project.key.as_str().into(),
            project.name.as_str().into(),
            text_param(project.repository.as_deref()),
            project.default_branch.as_str().into(),
            canonical("moves", &project.workflow.moves)?.into(),
            canonical("extra", &project.extra)?.into(),
        ];
        let sql = if self.is_v7() {
            params.push(
                project
                    .repository
                    .as_ref()
                    .map_or(Value::Null, |_| Value::from(self.next_seq)),
            );
            "INSERT INTO projects (key, name, repository, default_branch, moves, extra, bound_since) \
             VALUES (?, ?, ?, ?, ?, ?, ?)"
        } else {
            "INSERT INTO projects (key, name, repository, default_branch, moves, extra) \
             VALUES (?, ?, ?, ?, ?, ?)"
        };
        self.execute(sql, &params)?;
        let project_id = self.connection.last_insert_rowid();
        self.write_statuses(project_id, &project.workflow)?;
        Ok(taken_from)
    }

    pub fn rename_project(
        &mut self,
        project: &str,
        new_key: &str,
        take_key: bool,
    ) -> Result<Option<String>, StoreError> {
        let project_id = self.require_project_id(project)?;
        let current_key = self
            .project_key(project_id)?
            .ok_or_else(|| StoreError::NotFound {
                kind: Kind::Project,
                id: project.to_owned(),
            })?;
        if current_key == new_key {
            return Ok(None);
        }
        let taken_from = self.take_or_reserve_key(new_key, Some(project_id), take_key)?;
        self.execute(
            "UPDATE projects SET key = ? WHERE id = ?",
            &[new_key.into(), project_id.into()],
        )?;
        self.execute(
            "INSERT OR REPLACE INTO project_old_keys (key, project_id) VALUES (?, ?)",
            &[current_key.as_str().into(), project_id.into()],
        )?;
        Ok(taken_from)
    }

    fn take_or_reserve_key(
        &mut self,
        key: &str,
        self_project_id: Option<i64>,
        take_key: bool,
    ) -> Result<Option<String>, StoreError> {
        let Some(owner) = self.key_owner(key)? else {
            return Ok(None);
        };
        if self_project_id == Some(owner.project_id) {
            self.execute("DELETE FROM project_old_keys WHERE key = ?", &[key.into()])?;
            return Ok(None);
        }
        if !take_key {
            return Err(StoreError::KeyReserved(owner.current_key));
        }
        Ok(Some(self.release_key(&owner, key)?))
    }

    fn release_key(&mut self, owner: &KeyOwner, key: &str) -> Result<String, StoreError> {
        if !owner.is_current {
            self.execute("DELETE FROM project_old_keys WHERE key = ?", &[key.into()])?;
            return Ok(owner.current_key.clone());
        }
        let replacement = self.next_derived_key(&owner.current_key)?;
        self.execute(
            "UPDATE projects SET key = ? WHERE id = ?",
            &[replacement.as_str().into(), owner.project_id.into()],
        )?;
        Ok(replacement)
    }

    fn next_derived_key(&self, base: &str) -> Result<String, StoreError> {
        for suffix_number in 2u64.. {
            let suffix = suffix_number.to_string();
            let prefix_len = 10usize.saturating_sub(suffix.len()).max(1).min(base.len());
            let candidate = format!("{}{}", &base[..prefix_len], suffix);
            if self.key_owner(&candidate)?.is_none() {
                return Ok(candidate);
            }
        }
        unreachable!("unbounded integer suffix search")
    }

    pub fn held_claim_issues(&self, project_id: i64) -> Result<Vec<String>, StoreError> {
        Ok(self
            .rows(
                "SELECT p.key || '-' || i.number FROM issues i \
                 JOIN projects p ON p.id = i.project_id \
                 WHERE i.project_id = ? AND i.claim_holder IS NOT NULL ORDER BY i.number",
                &[project_id.into()],
            )?
            .iter()
            .map(|row| Cells(row).text(0))
            .collect())
    }

    pub fn update_project(
        &mut self,
        key: &str,
        changes: &ProjectChanges,
    ) -> Result<(), StoreError> {
        let project_id = self.require_project_id(key)?;
        if let Some(Some(repository)) = &changes.repository {
            self.refuse_bound_repository(Some(project_id), repository)?;
        }
        let repository_changed = if self.is_v7()
            && let Some(next_repo) = &changes.repository
        {
            let current = self
                .row(
                    "SELECT repository FROM projects WHERE id = ?",
                    &[project_id.into()],
                )?
                .and_then(|row| Cells(&row).opt_text(0));
            current != *next_repo
        } else {
            false
        };
        let extra = changes
            .extra
            .as_deref()
            .map(|extra| canonical("extra", extra))
            .transpose()?;
        let updates: [(&str, Option<Value>); 4] = [
            ("name", changes.name.as_deref().map(Value::from)),
            (
                "default_branch",
                changes.default_branch.as_deref().map(Value::from),
            ),
            (
                "repository",
                changes
                    .repository
                    .as_ref()
                    .map(|repository| text_param(repository.as_deref())),
            ),
            ("extra", extra.map(Value::from)),
        ];
        for (column, value) in updates {
            if let Some(value) = value {
                self.execute(
                    &format!(
                        "UPDATE projects SET {column} = ?1 WHERE id = ?2 AND {column} IS NOT ?1"
                    ),
                    &[value, project_id.into()],
                )?;
            }
        }
        if repository_changed && let Some(next_repo) = &changes.repository {
            let since = next_repo
                .as_ref()
                .map_or(Value::Null, |_| Value::from(self.next_seq));
            self.execute(
                "UPDATE projects SET bound_since = ? WHERE id = ?",
                &[since, project_id.into()],
            )?;
        }
        Ok(())
    }

    pub fn replace_workflow(&mut self, key: &str, workflow: &Workflow) -> Result<(), StoreError> {
        let project_id = self.require_project_id(key)?;
        self.execute(
            "UPDATE projects SET moves = ?1 WHERE id = ?2 AND moves IS NOT ?1",
            &[
                canonical("moves", &workflow.moves)?.into(),
                project_id.into(),
            ],
        )?;
        self.execute(
            "DELETE FROM statuses WHERE project_id = ?",
            &[project_id.into()],
        )?;
        self.write_statuses(project_id, workflow)
    }

    fn write_statuses(&self, project_id: i64, workflow: &Workflow) -> Result<(), StoreError> {
        for (position, status) in workflow.statuses.iter().enumerate() {
            self.execute(
                "INSERT INTO statuses (project_id, key, name, category, position) VALUES (?, ?, ?, ?, ?)",
                &[
                    project_id.into(),
                    status.key.as_str().into(),
                    status.name.as_str().into(),
                    status.category.as_str().into(),
                    Value::from(position as i64),
                ],
            )?;
        }
        Ok(())
    }

    fn refuse_bound_repository(
        &self,
        project_id: Option<i64>,
        repository: &str,
    ) -> Result<(), StoreError> {
        let bound = match project_id {
            Some(project_id) => self.row(
                "SELECT key FROM projects WHERE repository = ? AND id <> ?",
                &[repository.into(), project_id.into()],
            )?,
            None => self.row(
                "SELECT key FROM projects WHERE repository = ?",
                &[repository.into()],
            )?,
        };
        match bound {
            Some(row) => Err(StoreError::RepositoryBound(Cells(&row).text(0))),
            None => Ok(()),
        }
    }

    pub(crate) fn require_project_id(&self, key: &str) -> Result<i64, StoreError> {
        self.resolve_project_id(key)?
            .ok_or_else(|| StoreError::NotFound {
                kind: Kind::Project,
                id: key.to_owned(),
            })
    }

    pub(crate) fn require_issue_id(&self, id: &str) -> Result<i64, StoreError> {
        self.resolve_issue_id(id)?
            .ok_or_else(|| StoreError::NotFound {
                kind: Kind::Issue,
                id: id.to_owned(),
            })
    }

    pub fn create_issue(&mut self, issue: &NewIssue) -> Result<IssueCreated, StoreError> {
        if let Some(key) = &issue.client_key
            && let Some(existing) = self.keyed_issue(key)?
        {
            return Ok(IssueCreated::Existing(existing.id));
        }
        let project_id = self.require_project_id(&issue.project)?;
        let parent_id = issue
            .parent
            .as_deref()
            .map(|parent| self.require_issue_id(parent))
            .transpose()?;
        let numbered = self
            .row(
                "UPDATE projects SET next_number = next_number + 1 WHERE id = ? \
                 RETURNING key, next_number - 1",
                &[project_id.into()],
            )?
            .ok_or_else(|| StoreError::NotFound {
                kind: Kind::Project,
                id: issue.project.clone(),
            })?;
        let cells = Cells(&numbered);
        let project_key = cells.text(0);
        let number = cells.int(1);
        let id = format!("{project_key}-{number}");
        let order = match issue.order {
            Some(order) => order,
            None => self
                .row(
                    "SELECT coalesce(max(sort_order), 0) + 1 FROM issues WHERE project_id = ?",
                    &[project_id.into()],
                )?
                .map(|row| Cells(&row).real(0))
                .unwrap_or(1.0),
        };
        self.execute(
            "INSERT INTO issues (project_id, number, title, status, priority, assignee, parent_id, \
             milestone, sort_order, due, description, acceptance, \
             client_key, client_request, created_by, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                project_id.into(),
                number.into(),
                issue.title.as_str().into(),
                issue.status.as_str().into(),
                issue.priority.into(),
                text_param(canonical_opt("assignee", issue.assignee.as_deref())?.as_deref()),
                parent_id.map(Value::from).unwrap_or(Value::Null),
                text_param(issue.milestone.as_deref()),
                order.into(),
                text_param(issue.due.as_deref()),
                text_param(issue.description.as_deref()),
                text_param(issue.acceptance.as_deref()),
                text_param(issue.client_key.as_deref()),
                text_param(
                    canonical_opt("client request", issue.client_request.as_deref())?.as_deref(),
                ),
                canonical("created_by", &issue.created_by)?.into(),
                self.now.as_str().into(),
                self.now.as_str().into(),
            ],
        )?;
        let issue_id = self.connection.last_insert_rowid();
        self.insert_labels_by_id(issue_id, &issue.labels)?;
        if let Some(note) = &issue.notes {
            self.add_note_by_id(issue_id, note, &issue.created_by)?;
        }
        self.created.insert(issue_id);
        Ok(IssueCreated::Created(id))
    }

    fn set_column_by_id(
        &mut self,
        issue_id: i64,
        column: &str,
        value: Value,
    ) -> Result<bool, StoreError> {
        let changed = self.execute(
            &format!("UPDATE issues SET {column} = ?1 WHERE id = ?2 AND {column} IS NOT ?1"),
            &[value, issue_id.into()],
        )? > 0;
        if changed {
            self.revised.insert(issue_id);
        }
        Ok(changed)
    }

    pub fn update_fields(&mut self, id: &str, fields: &IssueFields) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        let assignee = match &fields.assignee {
            Some(assignee) => Some(text_param(
                canonical_opt("assignee", assignee.as_deref())?.as_deref(),
            )),
            None => None,
        };
        let text = |value: &Option<Option<String>>| {
            value.as_ref().map(|value| text_param(value.as_deref()))
        };
        let updates: [(&str, Option<Value>); 8] = [
            ("title", fields.title.as_deref().map(Value::from)),
            ("priority", fields.priority.map(Value::from)),
            ("assignee", assignee),
            ("milestone", text(&fields.milestone)),
            ("due", text(&fields.due)),
            ("description", text(&fields.description)),
            ("acceptance", text(&fields.acceptance)),
            ("evidence", text(&fields.evidence)),
        ];
        let mut changed = false;
        for (column, value) in updates {
            if let Some(value) = value {
                changed |= self.set_column_by_id(issue_id, column, value)?;
            }
        }
        Ok(changed)
    }

    pub fn add_note(&mut self, id: &str, text: &str, author: &str) -> Result<(), StoreError> {
        let issue_id = self.require_issue_id(id)?;
        self.add_note_by_id(issue_id, text, author)
    }

    fn add_note_by_id(
        &mut self,
        issue_id: i64,
        text: &str,
        author: &str,
    ) -> Result<(), StoreError> {
        self.execute(
            "INSERT INTO notes (issue_id, number, text, author, at) \
             SELECT ?1, coalesce(max(number), 0) + 1, ?2, ?3, ?4 FROM notes WHERE issue_id = ?1",
            &[
                issue_id.into(),
                text.into(),
                canonical("note author", author)?.into(),
                self.now.as_str().into(),
            ],
        )?;
        self.revised.insert(issue_id);
        Ok(())
    }

    pub fn set_status(&mut self, id: &str, status: &str) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        self.set_column_by_id(issue_id, "status", status.into())
    }

    pub fn set_parent(&mut self, id: &str, parent: Option<&str>) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        let parent_id = parent
            .map(|parent| self.require_issue_id(parent))
            .transpose()?;
        self.set_column_by_id(
            issue_id,
            "parent_id",
            parent_id.map(Value::from).unwrap_or(Value::Null),
        )
    }

    pub fn set_order(&mut self, id: &str, order: f64) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        self.set_column_by_id(issue_id, "sort_order", order.into())
    }

    pub fn take_claim(
        &mut self,
        id: &str,
        holder: &str,
        key: &str,
        branch: &str,
        worktree: &str,
    ) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        let mut params = vec![
            canonical("claim holder", holder)?.into(),
            key.into(),
            branch.into(),
            worktree.into(),
            self.now.as_str().into(),
        ];
        let sql = if self.is_v7() {
            params.push(branch.into());
            params.push(self.next_seq.into());
            "UPDATE issues SET claim_holder = ?, claim_key = ?, claim_branch = ?, claim_worktree = ?, \
             claim_since = ?, last_claim_branch = ?, last_claim_seq = ? \
             WHERE id = ? AND claim_holder IS NULL"
        } else {
            "UPDATE issues SET claim_holder = ?, claim_key = ?, claim_branch = ?, claim_worktree = ?, \
             claim_since = ? WHERE id = ? AND claim_holder IS NULL"
        };
        params.push(issue_id.into());
        let won = self.execute(sql, &params)? == 1;
        if won {
            self.revised.insert(issue_id);
        }
        Ok(won)
    }

    pub fn clear_claim(&mut self, id: &str) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        let cleared = self.execute(
            "UPDATE issues SET claim_holder = NULL, claim_key = NULL, claim_branch = NULL, \
             claim_worktree = NULL, claim_since = NULL WHERE id = ? AND claim_holder IS NOT NULL",
            &[issue_id.into()],
        )? == 1;
        if cleared {
            self.revised.insert(issue_id);
        }
        Ok(cleared)
    }

    pub fn set_labels(&mut self, id: &str, labels: &[String]) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        let wanted: BTreeSet<&str> = labels.iter().map(String::as_str).collect();
        let current_rows = self.rows(
            "SELECT label FROM labels WHERE issue_id = ?",
            &[issue_id.into()],
        )?;
        let current_labels: Vec<String> =
            current_rows.iter().map(|row| Cells(row).text(0)).collect();
        let current: BTreeSet<&str> = current_labels.iter().map(String::as_str).collect();
        if wanted == current {
            return Ok(false);
        }
        self.execute("DELETE FROM labels WHERE issue_id = ?", &[issue_id.into()])?;
        self.insert_labels_by_id(issue_id, labels)?;
        self.revised.insert(issue_id);
        Ok(true)
    }

    fn insert_labels_by_id(&self, issue_id: i64, labels: &[String]) -> Result<(), StoreError> {
        for label in labels.iter().collect::<BTreeSet<_>>() {
            self.execute(
                "INSERT INTO labels (issue_id, label) VALUES (?, ?)",
                &[issue_id.into(), label.as_str().into()],
            )?;
        }
        Ok(())
    }

    pub fn add_relation(
        &mut self,
        source: &str,
        kind: &str,
        target: &str,
    ) -> Result<bool, StoreError> {
        let source_id = self.require_issue_id(source)?;
        let target_id = self.require_issue_id(target)?;
        Ok(self.execute(
            "INSERT OR IGNORE INTO relations (source_id, kind, target_id) VALUES (?, ?, ?)",
            &[source_id.into(), kind.into(), target_id.into()],
        )? == 1)
    }

    pub fn remove_relation(
        &mut self,
        source: &str,
        kind: &str,
        target: &str,
    ) -> Result<bool, StoreError> {
        let (Some(source_id), Some(target_id)) = (
            self.resolve_issue_id(source)?,
            self.resolve_issue_id(target)?,
        ) else {
            return Ok(false);
        };
        self.execute(
            "DELETE FROM imported_relations WHERE source_id = ? AND kind = ? AND target_id = ?",
            &[source_id.into(), kind.into(), target_id.into()],
        )?;
        Ok(self.execute(
            "DELETE FROM relations WHERE source_id = ? AND kind = ? AND target_id = ?",
            &[source_id.into(), kind.into(), target_id.into()],
        )? == 1)
    }

    /// Adds a relation that an import made, and records it as the import's: a later import may remove it.
    pub fn add_imported_relation(
        &mut self,
        source: &str,
        kind: &str,
        target: &str,
    ) -> Result<bool, StoreError> {
        let source_id = self.require_issue_id(source)?;
        let target_id = self.require_issue_id(target)?;
        if !self.add_relation(source, kind, target)? {
            return Ok(false);
        }
        self.execute(
            "INSERT INTO imported_relations (source_id, kind, target_id) VALUES (?, ?, ?)",
            &[source_id.into(), kind.into(), target_id.into()],
        )?;
        Ok(true)
    }

    pub fn set_source(&mut self, id: &str, name: &str, key: &str) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        let project_id = self
            .row(
                "SELECT project_id FROM issues WHERE id = ?",
                &[issue_id.into()],
            )?
            .map(|row| Cells(&row).int(0))
            .ok_or_else(|| StoreError::NotFound {
                kind: Kind::Issue,
                id: id.to_owned(),
            })?;
        let changed = self.execute(
            "INSERT INTO sources (issue_id, project_id, name, key) VALUES (?1, ?2, ?3, ?4) \
             ON CONFLICT (issue_id) DO NOTHING",
            &[issue_id.into(), project_id.into(), name.into(), key.into()],
        )? > 0;
        if changed {
            self.revised.insert(issue_id);
        }
        Ok(changed)
    }

    pub fn set_finished_evidence(
        &mut self,
        id: &str,
        evidence: Option<&str>,
    ) -> Result<(), StoreError> {
        let Some(issue_id) = self.resolve_issue_id(id)? else {
            return Ok(());
        };
        self.execute(
            "UPDATE sources SET finished_evidence = ?1 WHERE issue_id = ?2 AND finished_evidence IS NOT ?1",
            &[text_param(evidence), issue_id.into()],
        )?;
        Ok(())
    }

    pub fn set_imported_links(
        &mut self,
        id: &str,
        links: &[ImportedLink],
    ) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        let wanted: BTreeSet<&ImportedLink> = links.iter().collect();
        let current = self.imported_links(id)?;
        if wanted == current.iter().collect::<BTreeSet<_>>() {
            return Ok(false);
        }
        self.execute(
            "DELETE FROM imported_links WHERE issue_id = ?",
            &[issue_id.into()],
        )?;
        for link in wanted {
            self.execute(
                "INSERT INTO imported_links (issue_id, kind, id) VALUES (?, ?, ?)",
                &[
                    issue_id.into(),
                    link.kind.as_str().into(),
                    link.id.as_str().into(),
                ],
            )?;
        }
        self.revised.insert(issue_id);
        Ok(true)
    }
}
