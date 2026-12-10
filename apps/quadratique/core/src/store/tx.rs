use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;

use super::backend::{Cells, SqlBackend, SqlValue, text_param};
use super::bundle::{
    GitLandingRow, ImportedLinkRow, IssueFieldsDiff, IssuePatch, IssueRow, NoteRow, Patch,
    ProjectFieldsDiff, ProjectPatch, ProjectRow, RelationRow, RowDelta, SavedViewsState, SlimIssue,
    SourceRow, diff_issue_fields, diff_project_fields, encode_labels_json, parse_labels_json,
    read_issue_row, read_project_row, read_saved_views_state,
};
use super::delta::{ChangedDelta, assemble_changed_delta};
use super::error::{Kind, StoreError};
use super::json::{canonical, canonical_opt};
use super::types::{
    ImportedLink, IssueCreated, IssueFields, KeyOwner, NewIssue, Project, ProjectChanges, Workflow,
};
use super::view::View;

pub struct Tx<'c> {
    view: View<'c>,
    now: String,
    next_seq: i64,
    created: BTreeSet<i64>,
    revised: BTreeSet<i64>,
    reason: Option<String>,
    created_projects: BTreeSet<i64>,
    before_projects: BTreeMap<i64, Option<ProjectRow>>,
    before_issues: BTreeMap<i64, Option<IssueRow>>,
    tracked_notes: BTreeMap<(i64, i64), Option<NoteRow>>,
    tracked_relations: BTreeMap<RelationRow, bool>,
    tracked_imported_relations: BTreeMap<RelationRow, bool>,
    tracked_sources: BTreeMap<i64, Option<SourceRow>>,
    tracked_imported_links: BTreeMap<ImportedLinkRow, bool>,
    tracked_landings: BTreeMap<(i64, String), Option<GitLandingRow>>,
    tracked_held_merges: BTreeMap<i64, bool>,
    before_saved_views: Option<SavedViewsState>,
}

pub(crate) struct TxFinished {
    pub(crate) reason: Option<String>,
    pub(crate) patch: Patch,
    pub(crate) delta: ChangedDelta,
    pub(crate) subject_issues: BTreeSet<i64>,
    pub(crate) subject_projects: BTreeSet<i64>,
    pub(crate) issue_keys: Vec<String>,
    pub(crate) project_keys: Vec<String>,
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
            created_projects: BTreeSet::new(),
            before_projects: BTreeMap::new(),
            before_issues: BTreeMap::new(),
            tracked_notes: BTreeMap::new(),
            tracked_relations: BTreeMap::new(),
            tracked_imported_relations: BTreeMap::new(),
            tracked_sources: BTreeMap::new(),
            tracked_imported_links: BTreeMap::new(),
            tracked_landings: BTreeMap::new(),
            tracked_held_merges: BTreeMap::new(),
            before_saved_views: None,
        }
    }

    pub(crate) fn next_seq(&self) -> i64 {
        self.next_seq
    }

    pub(crate) fn execute(&self, sql: &str, params: &[SqlValue]) -> Result<usize, StoreError> {
        self.view.backend().execute(sql, params)
    }

    pub fn set_reason(&mut self, reason: String) {
        self.reason = Some(reason);
    }

    pub fn now(&self) -> &str {
        &self.now
    }

    pub(crate) fn track_project(&mut self, project_id: i64) -> Result<(), StoreError> {
        if self.created_projects.contains(&project_id)
            || self.before_projects.contains_key(&project_id)
        {
            return Ok(());
        }
        let row = read_project_row(self.view.backend(), project_id)?;
        self.before_projects.insert(project_id, row);
        Ok(())
    }

    pub(crate) fn track_issue(&mut self, issue_id: i64) -> Result<(), StoreError> {
        if self.created.contains(&issue_id) || self.before_issues.contains_key(&issue_id) {
            return Ok(());
        }
        let row = read_issue_row(self.view.backend(), issue_id)?;
        self.before_issues.insert(issue_id, row);
        Ok(())
    }

    pub(crate) fn track_source(&mut self, issue_id: i64) -> Result<(), StoreError> {
        if !self.tracked_sources.contains_key(&issue_id) {
            let row = read_source_row(self.view.backend(), issue_id)?;
            self.tracked_sources.insert(issue_id, row);
        }
        Ok(())
    }

    pub(crate) fn track_landing(
        &mut self,
        issue_id: i64,
        git_commit: &str,
    ) -> Result<(), StoreError> {
        let key = (issue_id, git_commit.to_owned());
        if !self.tracked_landings.contains_key(&key) {
            let row = read_landing_row(self.view.backend(), issue_id, git_commit)?;
            self.tracked_landings.insert(key, row);
        }
        Ok(())
    }

    pub(crate) fn track_held_merge(&mut self, issue_id: i64) -> Result<(), StoreError> {
        let backend = self.view.backend();
        track_exists(&mut self.tracked_held_merges, issue_id, |&id| {
            Ok(backend
                .query_one("SELECT 1 FROM held_merges WHERE issue_id = ?", &[id.into()])?
                .is_some())
        })
    }

    pub(crate) fn track_saved_views(&mut self) -> Result<(), StoreError> {
        if self.before_saved_views.is_none() {
            self.before_saved_views = Some(read_saved_views_state(self.view.backend())?);
        }
        Ok(())
    }

    fn track_relation(&mut self, rel: RelationRow) -> Result<(), StoreError> {
        let backend = self.view.backend();
        track_exists(&mut self.tracked_relations, rel, |row| {
            relation_exists(backend, "relations", row)
        })
    }

    fn track_imported_relation(&mut self, rel: RelationRow) -> Result<(), StoreError> {
        let backend = self.view.backend();
        track_exists(&mut self.tracked_imported_relations, rel, |row| {
            relation_exists(backend, "imported_relations", row)
        })
    }

    pub fn flush_revisions(&mut self) -> Result<(), StoreError> {
        let pending: Vec<i64> = self.revised.difference(&self.created).copied().collect();
        for id in pending {
            self.track_issue(id)?;
            self.execute(
                "UPDATE issues SET revision = revision + 1, updated_at = ? WHERE id = ?",
                &[self.now.as_str().into(), id.into()],
            )?;
        }
        self.revised.clear();
        Ok(())
    }

    pub(crate) fn finish(mut self) -> Result<Option<TxFinished>, StoreError> {
        self.flush_revisions()?;
        let backend = self.view.backend();

        let (after_projects, projects) =
            finish_entity_patches(backend, &self.created_projects, &self.before_projects)?;

        let (after_issues, issues) =
            finish_entity_patches(backend, &self.created, &self.before_issues)?;

        let notes = finish_deltas(self.tracked_notes, |(issue_id, number)| {
            read_note_row(backend, issue_id, number)
        })?;
        let (relations_added, relations_removed) =
            finish_membership(self.tracked_relations, |rel| {
                relation_exists(backend, "relations", rel)
            })?;
        let sources = finish_deltas(self.tracked_sources, |issue_id| {
            read_source_row(backend, issue_id)
        })?;
        let (imported_links_added, imported_links_removed) =
            finish_membership(self.tracked_imported_links, |link| {
                Ok(backend
                    .query_one(
                        "SELECT 1 FROM imported_links WHERE issue_id = ? AND kind = ? AND id = ?",
                        &[
                            link.issue_id.into(),
                            link.kind.as_str().into(),
                            link.id.as_str().into(),
                        ],
                    )?
                    .is_some())
            })?;
        let (imported_relations_added, imported_relations_removed) =
            finish_membership(self.tracked_imported_relations, |rel| {
                relation_exists(backend, "imported_relations", rel)
            })?;

        let landing_deltas = finish_deltas(self.tracked_landings, |(issue_id, commit)| {
            read_landing_row(backend, issue_id, &commit)
        })?;
        let mut git_landings_added = Vec::new();
        let mut git_landings_removed = Vec::new();
        for delta in landing_deltas {
            match (delta.before, delta.after) {
                (None, Some(added)) => git_landings_added.push(added),
                (Some(removed), None) => git_landings_removed.push(removed),
                (Some(removed), Some(added)) => {
                    git_landings_removed.push(removed);
                    git_landings_added.push(added);
                }
                (None, None) => {}
            }
        }

        let (held_merges_added, held_merges_removed) =
            finish_membership(self.tracked_held_merges, |&id| {
                Ok(backend
                    .query_one("SELECT 1 FROM held_merges WHERE issue_id = ?", &[id.into()])?
                    .is_some())
            })?;

        let saved_views = match self.before_saved_views.take() {
            Some(before) => {
                let after = read_saved_views_state(backend)?;
                (before != after).then_some(super::bundle::FieldDiff { before, after })
            }
            None => None,
        };

        let patch = Patch {
            projects,
            issues,
            notes,
            relations_added,
            relations_removed,
            sources,
            imported_links_added,
            imported_links_removed,
            imported_relations_added,
            imported_relations_removed,
            git_landings_added,
            git_landings_removed,
            held_merges_added,
            held_merges_removed,
            saved_views,
        };

        if patch.is_empty() {
            return Ok(None);
        }

        let (subject_issues, subject_projects) = patch.subjects();

        let mut untouched_issues: BTreeMap<i64, SlimIssue> = BTreeMap::new();
        for &issue_id in &subject_issues {
            if !after_issues.contains_key(&issue_id)
                && let Some(row) = read_issue_row(backend, issue_id)?
            {
                untouched_issues.insert(issue_id, row.slim);
            }
        }

        let saved_views_delta = match &patch.saved_views {
            Some(diff)
                if diff.before.views != diff.after.views
                    || diff.before.revision != diff.after.revision =>
            {
                Some(self.view.saved_views()?)
            }
            _ => None,
        };

        let delta = assemble_changed_delta(
            &patch,
            &subject_issues,
            |id| self.before_projects.get(&id).and_then(|o| o.as_ref()),
            |id| after_projects.get(&id),
            |id| {
                if self.created.contains(&id) {
                    None
                } else if let Some(entry) = self.before_issues.get(&id) {
                    entry.as_ref().map(|row| &row.slim)
                } else {
                    untouched_issues.get(&id)
                }
            },
            |id| {
                after_issues
                    .get(&id)
                    .map(|row| &row.slim)
                    .or_else(|| untouched_issues.get(&id))
            },
            saved_views_delta,
        );

        let mut issue_keys = Vec::with_capacity(subject_issues.len());
        for &id in &subject_issues {
            if let Some(display) = self.view.live_issue_display_id(id)? {
                issue_keys.push(display);
            } else if let Some(Some(before)) = self.before_issues.get(&id)
                && let Some(proj_key) = self
                    .before_projects
                    .get(&before.slim.project_id)
                    .and_then(|o| o.as_ref())
                    .map(|p| p.key.clone())
                    .or_else(|| {
                        self.view
                            .live_project_key(before.slim.project_id)
                            .ok()
                            .flatten()
                    })
            {
                issue_keys.push(format!("{proj_key}-{}", before.slim.number));
            }
        }
        issue_keys.sort();
        issue_keys.dedup();

        let mut project_keys = Vec::with_capacity(subject_projects.len());
        for &id in &subject_projects {
            if let Some(key) = after_projects
                .get(&id)
                .map(|p| p.key.clone())
                .or_else(|| self.view.live_project_key(id).ok().flatten())
                .or_else(|| {
                    self.before_projects
                        .get(&id)
                        .and_then(|o| o.as_ref())
                        .map(|p| p.key.clone())
                })
            {
                project_keys.push(key);
            }
        }
        project_keys.sort();
        project_keys.dedup();

        Ok(Some(TxFinished {
            reason: self.reason,
            patch,
            delta,
            subject_issues,
            subject_projects,
            issue_keys,
            project_keys,
        }))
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
            self.refuse_bound("repository", None, repository)?;
        }
        if let Some(remote) = &project.remote {
            self.refuse_bound("remote", None, remote)?;
        }
        let taken_from = self.take_or_reserve_key(&project.key, None, take_key)?;
        let bound_since = if project.repository.is_some() || project.remote.is_some() {
            SqlValue::from(self.next_seq)
        } else {
            SqlValue::Null
        };
        let params = vec![
            project.key.as_str().into(),
            project.name.as_str().into(),
            text_param(project.repository.as_deref()),
            text_param(project.remote.as_deref()),
            project.default_branch.as_str().into(),
            canonical("moves", &project.workflow.moves)?.into(),
            canonical("extra", &project.extra)?.into(),
            bound_since,
        ];
        self.execute(
            "INSERT INTO projects (key, name, repository, remote, default_branch, moves, extra, bound_since) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
            &params,
        )?;
        let project_id = self.view.backend().last_insert_rowid();
        self.write_statuses(project_id, &project.workflow)?;
        self.created_projects.insert(project_id);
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
        self.track_project(project_id)?;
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
            self.track_project(owner.project_id)?;
            self.execute("DELETE FROM project_old_keys WHERE key = ?", &[key.into()])?;
            return Ok(None);
        }
        if !take_key {
            return Err(StoreError::KeyReserved(owner.current_key));
        }
        Ok(Some(self.release_key(&owner, key)?))
    }

    fn release_key(&mut self, owner: &KeyOwner, key: &str) -> Result<String, StoreError> {
        self.track_project(owner.project_id)?;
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
            self.refuse_bound("repository", Some(project_id), repository)?;
        }
        if let Some(Some(remote)) = &changes.remote {
            self.refuse_bound("remote", Some(project_id), remote)?;
        }
        self.track_project(project_id)?;
        let (current_repo, current_remote, current_bound_since) = self
            .row(
                "SELECT repository, remote, bound_since FROM projects WHERE id = ?",
                &[project_id.into()],
            )?
            .map(|row| {
                let cells = Cells(&row);
                (cells.opt_text(0), cells.opt_text(1), cells.opt_int(2))
            })
            .unwrap_or((None, None, None));
        let extra = changes
            .extra
            .as_deref()
            .map(|extra| canonical("extra", extra))
            .transpose()?;
        let updates: [(&str, Option<SqlValue>); 5] = [
            ("name", changes.name.as_deref().map(SqlValue::from)),
            (
                "default_branch",
                changes.default_branch.as_deref().map(SqlValue::from),
            ),
            (
                "repository",
                changes
                    .repository
                    .as_ref()
                    .map(|repository| text_param(repository.as_deref())),
            ),
            (
                "remote",
                changes
                    .remote
                    .as_ref()
                    .map(|remote| text_param(remote.as_deref())),
            ),
            ("extra", extra.map(SqlValue::from)),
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
        let next_repo = changes.repository.as_ref().unwrap_or(&current_repo);
        let next_remote = changes.remote.as_ref().unwrap_or(&current_remote);
        let repo_changed = changes
            .repository
            .as_ref()
            .is_some_and(|next| *next != current_repo);
        let remote_changed = changes
            .remote
            .as_ref()
            .is_some_and(|next| *next != current_remote);
        let next_bound_since = if next_repo.is_none() && next_remote.is_none() {
            None
        } else if changes.preserve_bound_since {
            current_bound_since.or(Some(self.next_seq))
        } else if repo_changed
            || (remote_changed && current_remote.is_some())
            || (current_bound_since.is_none() && (next_repo.is_some() || next_remote.is_some()))
        {
            Some(self.next_seq)
        } else {
            current_bound_since
        };
        if next_bound_since != current_bound_since {
            self.execute(
                "UPDATE projects SET bound_since = ? WHERE id = ?",
                &[
                    next_bound_since.map_or(SqlValue::Null, SqlValue::from),
                    project_id.into(),
                ],
            )?;
        }
        Ok(())
    }

    pub fn replace_workflow(&mut self, key: &str, workflow: &Workflow) -> Result<(), StoreError> {
        let project_id = self.require_project_id(key)?;
        self.track_project(project_id)?;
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
                    SqlValue::from(position as i64),
                ],
            )?;
        }
        Ok(())
    }

    fn refuse_bound(
        &self,
        column: &str,
        project_id: Option<i64>,
        value: &str,
    ) -> Result<(), StoreError> {
        let bound = match project_id {
            Some(project_id) => self.row(
                &format!("SELECT key FROM projects WHERE {column} = ? AND id <> ?"),
                &[value.into(), project_id.into()],
            )?,
            None => self.row(
                &format!("SELECT key FROM projects WHERE {column} = ?"),
                &[value.into()],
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
        self.track_project(project_id)?;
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
        let labels_json = encode_labels_json(&issue.labels);
        self.execute(
            "INSERT INTO issues (project_id, number, title, status, priority, assignee, parent_id, \
             milestone, sort_order, due, description, acceptance, labels, \
             client_key, client_request, created_by, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                project_id.into(),
                number.into(),
                issue.title.as_str().into(),
                issue.status.as_str().into(),
                issue.priority.into(),
                text_param(canonical_opt("assignee", issue.assignee.as_deref())?.as_deref()),
                parent_id.map(SqlValue::from).unwrap_or(SqlValue::Null),
                text_param(issue.milestone.as_deref()),
                order.into(),
                text_param(issue.due.as_deref()),
                text_param(issue.description.as_deref()),
                text_param(issue.acceptance.as_deref()),
                labels_json.into(),
                text_param(issue.client_key.as_deref()),
                text_param(
                    canonical_opt("client request", issue.client_request.as_deref())?.as_deref(),
                ),
                canonical("created_by", &issue.created_by)?.into(),
                self.now.as_str().into(),
                self.now.as_str().into(),
            ],
        )?;
        let issue_id = self.view.backend().last_insert_rowid();
        self.created.insert(issue_id);
        if let Some(note) = &issue.notes {
            self.add_note_by_id(issue_id, note, &issue.created_by)?;
        }
        Ok(IssueCreated::Created(id))
    }

    fn set_column_by_id(
        &mut self,
        issue_id: i64,
        column: &str,
        value: SqlValue,
    ) -> Result<bool, StoreError> {
        self.track_issue(issue_id)?;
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
        let updates: [(&str, Option<SqlValue>); 8] = [
            ("title", fields.title.as_deref().map(SqlValue::from)),
            ("priority", fields.priority.map(SqlValue::from)),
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
        self.track_issue(issue_id)?;
        let number = self
            .row(
                "SELECT coalesce(max(number), 0) + 1 FROM notes WHERE issue_id = ?",
                &[issue_id.into()],
            )?
            .map(|row| Cells(&row).int(0))
            .unwrap_or(1);
        self.tracked_notes.entry((issue_id, number)).or_insert(None);
        self.execute(
            "INSERT INTO notes (issue_id, number, text, author, at) VALUES (?, ?, ?, ?, ?)",
            &[
                issue_id.into(),
                number.into(),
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
            parent_id.map(SqlValue::from).unwrap_or(SqlValue::Null),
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
        machine: Option<&str>,
    ) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        self.track_issue(issue_id)?;
        let params = vec![
            canonical("claim holder", holder)?.into(),
            key.into(),
            branch.into(),
            worktree.into(),
            text_param(machine),
            self.now.as_str().into(),
            branch.into(),
            self.next_seq.into(),
            issue_id.into(),
        ];
        let won = self.execute(
            "UPDATE issues SET claim_holder = ?, claim_key = ?, claim_branch = ?, claim_worktree = ?, \
             claim_machine = ?, claim_since = ?, last_claim_branch = ?, last_claim_seq = ? \
             WHERE id = ? AND claim_holder IS NULL",
            &params,
        )? == 1;
        if won {
            self.revised.insert(issue_id);
        }
        Ok(won)
    }

    pub fn clear_claim(&mut self, id: &str) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        self.track_issue(issue_id)?;
        let cleared = self.execute(
            "UPDATE issues SET claim_holder = NULL, claim_key = NULL, claim_branch = NULL, \
             claim_worktree = NULL, claim_machine = NULL, claim_since = NULL \
             WHERE id = ? AND claim_holder IS NOT NULL",
            &[issue_id.into()],
        )? == 1;
        if cleared {
            self.revised.insert(issue_id);
        }
        Ok(cleared)
    }

    pub fn set_labels(&mut self, id: &str, labels: &[String]) -> Result<bool, StoreError> {
        let issue_id = self.require_issue_id(id)?;
        let raw = self
            .row("SELECT labels FROM issues WHERE id = ?", &[issue_id.into()])?
            .map(|row| Cells(&row).text(0))
            .unwrap_or_else(|| "[]".to_owned());
        let current = parse_labels_json(&raw)?;
        let wanted_json = encode_labels_json(labels);
        if encode_labels_json(&current) == wanted_json {
            return Ok(false);
        }
        self.set_column_by_id(issue_id, "labels", wanted_json.into())
    }

    pub fn add_relation(
        &mut self,
        source: &str,
        kind: &str,
        target: &str,
    ) -> Result<bool, StoreError> {
        let source_id = self.require_issue_id(source)?;
        let target_id = self.require_issue_id(target)?;
        self.track_relation(RelationRow {
            source_id,
            kind: kind.to_owned(),
            target_id,
        })?;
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
        let row = RelationRow {
            source_id,
            kind: kind.to_owned(),
            target_id,
        };
        self.track_imported_relation(row.clone())?;
        self.track_relation(row)?;
        self.execute(
            "DELETE FROM imported_relations WHERE source_id = ? AND kind = ? AND target_id = ?",
            &[source_id.into(), kind.into(), target_id.into()],
        )?;
        Ok(self.execute(
            "DELETE FROM relations WHERE source_id = ? AND kind = ? AND target_id = ?",
            &[source_id.into(), kind.into(), target_id.into()],
        )? == 1)
    }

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
        self.track_imported_relation(RelationRow {
            source_id,
            kind: kind.to_owned(),
            target_id,
        })?;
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
        self.track_issue(issue_id)?;
        self.track_source(issue_id)?;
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
        self.track_source(issue_id)?;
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
        let current_set: BTreeSet<&ImportedLink> = current.iter().collect();
        if wanted == current_set {
            return Ok(false);
        }
        self.track_issue(issue_id)?;
        for link in &current {
            self.tracked_imported_links
                .entry(ImportedLinkRow {
                    issue_id,
                    kind: link.kind.clone(),
                    id: link.id.clone(),
                })
                .or_insert(true);
        }
        for link in &wanted {
            self.tracked_imported_links
                .entry(ImportedLinkRow {
                    issue_id,
                    kind: link.kind.clone(),
                    id: link.id.clone(),
                })
                .or_insert(false);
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

fn track_exists<K: Ord>(
    map: &mut BTreeMap<K, bool>,
    key: K,
    check: impl FnOnce(&K) -> Result<bool, StoreError>,
) -> Result<(), StoreError> {
    if let std::collections::btree_map::Entry::Vacant(entry) = map.entry(key) {
        let existed = check(entry.key())?;
        entry.insert(existed);
    }
    Ok(())
}

fn finish_membership<K: Clone>(
    tracked: BTreeMap<K, bool>,
    check_after: impl Fn(&K) -> Result<bool, StoreError>,
) -> Result<(Vec<K>, Vec<K>), StoreError> {
    let mut added = Vec::new();
    let mut removed = Vec::new();
    for (key, existed_before) in tracked {
        let exists_after = check_after(&key)?;
        if !existed_before && exists_after {
            added.push(key);
        } else if existed_before && !exists_after {
            removed.push(key);
        }
    }
    Ok((added, removed))
}

trait EntityPatchOps<F, P>: Sized + Clone {
    fn read(backend: &dyn SqlBackend, id: i64) -> Result<Option<Self>, StoreError>;
    fn into_create(self) -> P;
    fn into_update(id: i64, fields: F) -> P;
    fn into_delete(self) -> P;
    fn diff_fields(&self, after: &Self) -> F;
    fn fields_empty(fields: &F) -> bool;
}

impl EntityPatchOps<ProjectFieldsDiff, ProjectPatch> for ProjectRow {
    fn read(backend: &dyn SqlBackend, id: i64) -> Result<Option<Self>, StoreError> {
        read_project_row(backend, id)
    }

    fn into_create(self) -> ProjectPatch {
        ProjectPatch::Create {
            project: Box::new(self),
        }
    }

    fn into_update(id: i64, fields: ProjectFieldsDiff) -> ProjectPatch {
        ProjectPatch::Update {
            id,
            fields: Box::new(fields),
        }
    }

    fn into_delete(self) -> ProjectPatch {
        ProjectPatch::Delete {
            project: Box::new(self),
        }
    }

    fn diff_fields(&self, after: &Self) -> ProjectFieldsDiff {
        diff_project_fields(self, after)
    }

    fn fields_empty(fields: &ProjectFieldsDiff) -> bool {
        fields.is_empty()
    }
}

impl EntityPatchOps<IssueFieldsDiff, IssuePatch> for IssueRow {
    fn read(backend: &dyn SqlBackend, id: i64) -> Result<Option<Self>, StoreError> {
        read_issue_row(backend, id)
    }

    fn into_create(self) -> IssuePatch {
        IssuePatch::Create {
            issue: Box::new(self),
        }
    }

    fn into_update(id: i64, fields: IssueFieldsDiff) -> IssuePatch {
        IssuePatch::Update {
            id,
            fields: Box::new(fields),
        }
    }

    fn into_delete(self) -> IssuePatch {
        IssuePatch::Delete {
            issue: Box::new(self),
        }
    }

    fn diff_fields(&self, after: &Self) -> IssueFieldsDiff {
        diff_issue_fields(self, after)
    }

    fn fields_empty(fields: &IssueFieldsDiff) -> bool {
        fields.is_empty()
    }
}

fn finish_entity_patches<R: EntityPatchOps<F, P>, F, P>(
    backend: &dyn SqlBackend,
    created: &BTreeSet<i64>,
    before_map: &BTreeMap<i64, Option<R>>,
) -> Result<(BTreeMap<i64, R>, Vec<P>), StoreError> {
    let mut after_map = BTreeMap::new();
    let mut patches = Vec::new();
    for &id in created {
        if let Some(row) = R::read(backend, id)? {
            patches.push(row.clone().into_create());
            after_map.insert(id, row);
        }
    }
    for (&id, before) in before_map {
        let after = R::read(backend, id)?;
        match (before, after) {
            (None, Some(row)) => {
                patches.push(row.clone().into_create());
                after_map.insert(id, row);
            }
            (Some(old), Some(new)) => {
                let fields = old.diff_fields(&new);
                if !R::fields_empty(&fields) {
                    patches.push(R::into_update(id, fields));
                }
                after_map.insert(id, new);
            }
            (Some(old), None) => patches.push(old.clone().into_delete()),
            (None, None) => {}
        }
    }
    Ok((after_map, patches))
}

fn finish_deltas<K, V: Clone + PartialEq>(
    tracked: BTreeMap<K, Option<V>>,
    read_after: impl Fn(K) -> Result<Option<V>, StoreError>,
) -> Result<Vec<RowDelta<V>>, StoreError> {
    let mut deltas = Vec::new();
    for (key, before) in tracked {
        let after = read_after(key)?;
        if before != after {
            deltas.push(RowDelta { before, after });
        }
    }
    Ok(deltas)
}

fn relation_exists(
    backend: &dyn SqlBackend,
    table: &str,
    rel: &RelationRow,
) -> Result<bool, StoreError> {
    Ok(backend
        .query_one(
            &format!("SELECT 1 FROM {table} WHERE source_id = ? AND kind = ? AND target_id = ?"),
            &[
                rel.source_id.into(),
                rel.kind.as_str().into(),
                rel.target_id.into(),
            ],
        )?
        .is_some())
}

fn read_note_row(
    backend: &dyn SqlBackend,
    issue_id: i64,
    number: i64,
) -> Result<Option<NoteRow>, StoreError> {
    Ok(backend
        .query_one(
            "SELECT text, author, at FROM notes WHERE issue_id = ? AND number = ?",
            &[issue_id.into(), number.into()],
        )?
        .map(|row| {
            let cells = Cells(&row);
            NoteRow {
                issue_id,
                number,
                text: cells.text(0),
                author: cells.text(1),
                at: cells.text(2),
            }
        }))
}

fn read_source_row(
    backend: &dyn SqlBackend,
    issue_id: i64,
) -> Result<Option<SourceRow>, StoreError> {
    Ok(backend
        .query_one(
            "SELECT project_id, name, key, finished_evidence FROM sources WHERE issue_id = ?",
            &[issue_id.into()],
        )?
        .map(|row| {
            let cells = Cells(&row);
            SourceRow {
                issue_id,
                project_id: cells.int(0),
                name: cells.text(1),
                key: cells.text(2),
                finished_evidence: cells.opt_text(3),
            }
        }))
}

fn read_landing_row(
    backend: &dyn SqlBackend,
    issue_id: i64,
    git_commit: &str,
) -> Result<Option<GitLandingRow>, StoreError> {
    Ok(backend
        .query_one(
            "SELECT project_id, branch, landed_in FROM git_landings WHERE issue_id = ? AND git_commit = ?",
            &[issue_id.into(), git_commit.into()],
        )?
        .map(|row| {
            let cells = Cells(&row);
            GitLandingRow {
                issue_id,
                git_commit: git_commit.to_owned(),
                project_id: cells.int(0),
                branch: cells.opt_text(1),
                landed_in: cells.text(2),
            }
        }))
}
