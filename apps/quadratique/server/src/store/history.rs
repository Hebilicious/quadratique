use super::engine::Cells;
use super::error::StoreError;
use super::json;
use super::message::Message;
use super::migrate::schema_version;
use super::types::{Change, FieldChange, Page, Subject};
use super::view::{View, commit_is_v6, migration_where};
use doltlite::{Row, Value};
use serde_json::json;
use std::collections::BTreeSet;

#[derive(Clone, Copy)]
enum Shape {
    Text,
    Number,
    Json,
    ProjectId,
    IssueId,
}

const LEGACY_ISSUE_FIELDS: &[(&str, &str, Shape)] = &[
    ("project", "project", Shape::Text),
    ("title", "title", Shape::Text),
    ("status", "status", Shape::Text),
    ("priority", "priority", Shape::Number),
    ("assignee", "assignee", Shape::Json),
    ("parent", "parent", Shape::Text),
    ("milestone", "milestone", Shape::Text),
    ("sort_order", "order", Shape::Number),
    ("due", "due", Shape::Text),
    ("description", "description", Shape::Text),
    ("acceptance", "acceptance", Shape::Text),
    ("notes", "notes", Shape::Text),
    ("evidence", "evidence", Shape::Text),
    ("revision", "revision", Shape::Number),
    ("created_by", "createdBy", Shape::Json),
    ("created_at", "createdAt", Shape::Text),
    ("updated_at", "updatedAt", Shape::Text),
];

const V6_ISSUE_FIELDS: &[(&str, &str, Shape)] = &[
    ("project_id", "project", Shape::ProjectId),
    ("title", "title", Shape::Text),
    ("status", "status", Shape::Text),
    ("priority", "priority", Shape::Number),
    ("assignee", "assignee", Shape::Json),
    ("parent_id", "parent", Shape::IssueId),
    ("milestone", "milestone", Shape::Text),
    ("sort_order", "order", Shape::Number),
    ("due", "due", Shape::Text),
    ("description", "description", Shape::Text),
    ("acceptance", "acceptance", Shape::Text),
    ("evidence", "evidence", Shape::Text),
    ("revision", "revision", Shape::Number),
    ("created_by", "createdBy", Shape::Json),
    ("created_at", "createdAt", Shape::Text),
    ("updated_at", "updatedAt", Shape::Text),
];

const CLAIM_COLUMNS: [&str; 4] = [
    "claim_holder",
    "claim_branch",
    "claim_worktree",
    "claim_since",
];

const CLAIM_OPERATION: &str = "issue.claim";
const LANDING_OPERATION: &str = "git.merged";

const LEGACY_PROJECT_FIELDS: &[(&str, &str, Shape)] = &[
    ("name", "name", Shape::Text),
    ("repository", "repository", Shape::Text),
    ("default_branch", "defaultBranch", Shape::Text),
    ("extra", "extra", Shape::Json),
];

const V6_PROJECT_FIELDS: &[(&str, &str, Shape)] = &[
    ("key", "key", Shape::Text),
    ("name", "name", Shape::Text),
    ("repository", "repository", Shape::Text),
    ("default_branch", "defaultBranch", Shape::Text),
    ("extra", "extra", Shape::Json),
];

struct Entry {
    seq: i64,
    project_id: i64,
    issue_id: i64,
    project: String,
    issue: String,
    hash: String,
    parent: String,
    message: Message,
}

impl View<'_> {
    pub fn history(
        &self,
        subject: &Subject,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Change>, StoreError> {
        let live_v6 = schema_version(self.connection)? >= 6;
        if live_v6 {
            self.history_v6(subject, cursor, limit)
        } else {
            self.legacy_history(subject, cursor, limit)
        }
    }

    fn history_v6(
        &self,
        subject: &Subject,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Change>, StoreError> {
        let mut conditions = Vec::new();
        let mut params: Vec<Value> = Vec::new();
        match subject {
            Subject::Board => {}
            Subject::Project(key) => {
                let Some(project_id) = self.resolve_live_project_id(key)? else {
                    return Ok(Page {
                        items: Vec::new(),
                        next_cursor: None,
                    });
                };
                conditions.push("s.project_id = ?");
                params.push(project_id.into());
            }
            Subject::Issue(id) => {
                let Some(issue_id) = self.resolve_live_issue_id(id)? else {
                    return Ok(Page {
                        items: Vec::new(),
                        next_cursor: None,
                    });
                };
                conditions.push("s.issue_id = ?");
                params.push(issue_id.into());
            }
        }
        if let Some(bound) = self.bound() {
            conditions.push("s.seq <= ?");
            params.push(bound.into());
        }
        if let Some(cursor) = cursor {
            let (seq, project_id, issue_id) = parse_history_cursor_v6(cursor)?;
            conditions.push(
                "(s.seq < ? OR (s.seq = ? AND (s.project_id > ? OR (s.project_id = ? AND s.issue_id > ?))))",
            );
            params.extend([
                seq.into(),
                seq.into(),
                project_id.into(),
                project_id.into(),
                issue_id.into(),
            ]);
        }
        let condition = if conditions.is_empty() {
            "1".to_owned()
        } else {
            conditions.join(" AND ")
        };
        params.push(Value::from(limit as i64 + 1));
        let sql = format!(
            "SELECT s.seq, s.project_id, s.issue_id, COALESCE(p.key, ''), \
             COALESCE(pi.key || '-' || i.number, ''), c.hash, c.parent, c.message \
             FROM commit_subjects s \
             JOIN commit_index c ON c.seq = s.seq \
             LEFT JOIN projects p ON p.id = s.project_id \
             LEFT JOIN issues i ON i.id = s.issue_id \
             LEFT JOIN projects pi ON pi.id = i.project_id \
             WHERE {condition} ORDER BY s.seq DESC, s.project_id, s.issue_id LIMIT ?"
        );
        let mut entries = self
            .rows(&sql, &params)?
            .iter()
            .map(entry_from_v6_row)
            .collect::<Result<Vec<_>, StoreError>>()?;
        let next_cursor = if entries.len() > limit {
            entries.truncate(limit);
            entries
                .last()
                .map(|entry| format!("h:{}:{}:{}", entry.seq, entry.project_id, entry.issue_id))
        } else {
            None
        };
        let mut items = Vec::with_capacity(entries.len());
        let mut m6_hash: Option<Option<String>> = None;
        for entry in entries {
            let fields = if commit_is_v6(self.connection, &entry.hash) {
                if entry.issue_id == 0 {
                    self.v6_project_fields(&entry.parent, &entry.hash, entry.project_id)?
                } else {
                    self.v6_issue_fields(&entry.parent, &entry.hash, entry.issue_id)?
                }
            } else if entry.issue_id == 0 {
                let legacy_key = self.legacy_project_key(entry.project_id, &mut m6_hash)?;
                self.legacy_project_fields(&entry.parent, &entry.hash, &legacy_key)?
            } else {
                let legacy_id = self.legacy_issue_id(entry.issue_id, &mut m6_hash)?;
                self.legacy_issue_fields(&entry.parent, &entry.hash, &legacy_id)?
            };
            let has_issue = entry.issue_id != 0;
            items.push(change_from_entry(entry, has_issue, fields));
        }
        Ok(Page { items, next_cursor })
    }

    fn legacy_history(
        &self,
        subject: &Subject,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<Change>, StoreError> {
        let mut conditions = Vec::new();
        let mut params: Vec<Value> = Vec::new();
        match subject {
            Subject::Board => {}
            Subject::Project(key) => {
                conditions.push("s.project = ?");
                params.push(key.as_str().into());
            }
            Subject::Issue(id) => {
                conditions.push("s.issue = ?");
                params.push(id.as_str().into());
            }
        }
        if let Some(bound) = self.bound() {
            conditions.push("s.seq <= ?");
            params.push(bound.into());
        }
        if let Some(cursor) = cursor {
            let (seq, project, issue) = parse_history_cursor(cursor)?;
            conditions.push(
                "(s.seq < ? OR (s.seq = ? AND (s.project > ? OR (s.project = ? AND s.issue > ?))))",
            );
            params.extend([
                seq.into(),
                seq.into(),
                project.as_str().into(),
                project.as_str().into(),
                issue.as_str().into(),
            ]);
        }
        let condition = if conditions.is_empty() {
            "1".to_owned()
        } else {
            conditions.join(" AND ")
        };
        params.push(Value::from(limit as i64 + 1));
        let sql = format!(
            "SELECT s.seq, s.project, s.issue, c.hash, c.parent, c.message \
             FROM commit_subjects s JOIN commit_index c ON c.seq = s.seq \
             WHERE {condition} ORDER BY s.seq DESC, s.project, s.issue LIMIT ?"
        );
        let mut entries = self
            .rows(&sql, &params)?
            .iter()
            .map(entry_from_row)
            .collect::<Result<Vec<_>, StoreError>>()?;
        let next_cursor = if entries.len() > limit {
            entries.truncate(limit);
            entries
                .last()
                .map(|entry| format!("h:{}:{}:{}", entry.seq, entry.project, entry.issue))
        } else {
            None
        };
        let items = entries
            .into_iter()
            .map(|entry| {
                let fields = if entry.issue.is_empty() {
                    self.legacy_project_fields(&entry.parent, &entry.hash, &entry.project)?
                } else {
                    self.legacy_issue_fields(&entry.parent, &entry.hash, &entry.issue)?
                };
                let has_issue = !entry.issue.is_empty();
                Ok(change_from_entry(entry, has_issue, fields))
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        Ok(Page { items, next_cursor })
    }

    /// The branch of the last claim on `issue` and the position of that claim's commit, in this
    /// view; it stays after the claim ends.
    pub fn last_claim(&self, issue: &str) -> Result<Option<(String, i64)>, StoreError> {
        if self.is_v7() {
            let Some(issue_id) = self.resolve_issue_id(issue)? else {
                return Ok(None);
            };
            let sql = format!(
                "SELECT last_claim_branch, last_claim_seq FROM {} WHERE id = ?",
                self.table("issues")
            );
            return Ok(self.row(&sql, &[issue_id.into()])?.and_then(|row| {
                let cells = Cells(&row);
                cells.opt_text(0).zip(cells.opt_int(1))
            }));
        }
        let live_v6 = schema_version(self.connection)? >= 6;
        if !live_v6 {
            let Some((seq, hash)) =
                self.last_issue_commit("s.issue", issue.into(), CLAIM_OPERATION)?
            else {
                return Ok(None);
            };
            return Ok(self
                .claim_branch_at(&hash, issue.into())?
                .map(|branch| (branch, seq)));
        }
        let Some(issue_id) = self.resolve_for_history_issue(issue)? else {
            return Ok(None);
        };
        let Some((seq, hash)) =
            self.last_issue_commit("s.issue_id", issue_id.into(), CLAIM_OPERATION)?
        else {
            return Ok(None);
        };
        let id_param = if commit_is_v6(self.connection, &hash) {
            issue_id.into()
        } else {
            let mut m6_hash = None;
            self.legacy_issue_id(issue_id, &mut m6_hash)?.into()
        };
        Ok(self
            .claim_branch_at(&hash, id_param)?
            .map(|branch| (branch, seq)))
    }

    fn claim_branch_at(&self, hash: &str, id: Value) -> Result<Option<String>, StoreError> {
        Ok(self
            .row(
                &format!("SELECT claim_branch FROM dolt_at_issues('{hash}') WHERE id = ?"),
                &[id],
            )?
            .and_then(|row| Cells(&row).opt_text(0)))
    }

    /// The position of the last commit in which the ref watcher recorded a landing of `issue`.
    pub fn last_landing(&self, issue: &str) -> Result<Option<i64>, StoreError> {
        if self.is_v7() {
            let Some(issue_id) = self.resolve_issue_id(issue)? else {
                return Ok(None);
            };
            let sql = format!(
                "SELECT last_landing_seq FROM {} WHERE id = ?",
                self.table("issues")
            );
            return Ok(self
                .row(&sql, &[issue_id.into()])?
                .and_then(|row| Cells(&row).opt_int(0)));
        }
        let live_v6 = schema_version(self.connection)? >= 6;
        if !live_v6 {
            return Ok(self
                .last_issue_commit("s.issue", issue.into(), LANDING_OPERATION)?
                .map(|(seq, _)| seq));
        }
        let Some(issue_id) = self.resolve_for_history_issue(issue)? else {
            return Ok(None);
        };
        Ok(self
            .last_issue_commit("s.issue_id", issue_id.into(), LANDING_OPERATION)?
            .map(|(seq, _)| seq))
    }

    fn resolve_for_history_issue(&self, id: &str) -> Result<Option<i64>, StoreError> {
        if self.is_v6() {
            self.resolve_issue_id(id)
        } else {
            self.resolve_live_issue_id(id)
        }
    }

    fn resolve_for_history_project(&self, key: &str) -> Result<Option<i64>, StoreError> {
        if self.is_v6() {
            self.resolve_project_id(key)
        } else {
            self.resolve_live_project_id(key)
        }
    }

    fn last_issue_commit(
        &self,
        column: &str,
        issue: Value,
        operation: &str,
    ) -> Result<Option<(i64, String)>, StoreError> {
        let first_line = format!("{operation}\n\n");
        let mut sql = format!(
            "SELECT c.seq, c.hash FROM commit_subjects s \
             JOIN commit_index c ON c.seq = s.seq \
             WHERE {column} = ? AND substr(c.message, 1, ?) = ?"
        );
        let mut params: Vec<Value> = vec![
            issue,
            (first_line.len() as i64).into(),
            first_line.as_str().into(),
        ];
        if let Some(bound) = self.bound() {
            sql.push_str(" AND s.seq <= ?");
            params.push(bound.into());
        }
        sql.push_str(" ORDER BY s.seq DESC LIMIT 1");
        Ok(self.row(&sql, &params)?.map(|row| {
            let cells = Cells(&row);
            (cells.int(0), cells.text(1))
        }))
    }

    /// The position of the first commit since which `project` has been bound to the repository it
    /// is bound to in this view; `None` when it is bound to none.
    pub fn bound_since(&self, project: &str) -> Result<Option<i64>, StoreError> {
        if self.is_v7() {
            let Some(project_id) = self.resolve_project_id(project)? else {
                return Ok(None);
            };
            let sql = format!(
                "SELECT bound_since FROM {} WHERE id = ?",
                self.table("projects")
            );
            return Ok(self
                .row(&sql, &[project_id.into()])?
                .and_then(|row| Cells(&row).opt_int(0)));
        }
        let live_v6 = schema_version(self.connection)? >= 6;
        let (where_clause, param, project_id) = if live_v6 {
            let Some(project_id) = self.resolve_for_history_project(project)? else {
                return Ok(None);
            };
            (
                "s.project_id = ? AND s.issue_id = 0",
                project_id.into(),
                Some(project_id),
            )
        } else {
            ("s.project = ? AND s.issue = ''", project.into(), None)
        };
        let mut sql = format!(
            "SELECT c.seq, c.hash FROM commit_subjects s \
             JOIN commit_index c ON c.seq = s.seq \
             WHERE {where_clause}"
        );
        let mut params: Vec<Value> = vec![param];
        if let Some(bound) = self.bound() {
            sql.push_str(" AND s.seq <= ?");
            params.push(bound.into());
        }
        sql.push_str(" ORDER BY s.seq DESC");
        let mut bound: Option<String> = None;
        let mut since = None;
        let mut m6_hash = None;
        for row in self.rows(&sql, &params)? {
            let cells = Cells(&row);
            let hash = cells.text(1);
            let repository = match project_id {
                Some(project_id) if commit_is_v6(self.connection, &hash) => self.row(
                    &format!("SELECT repository FROM dolt_at_projects('{hash}') WHERE id = ?"),
                    &[project_id.into()],
                )?,
                Some(project_id) => {
                    let legacy_key = self.legacy_project_key(project_id, &mut m6_hash)?;
                    self.row(
                        &format!("SELECT repository FROM dolt_at_projects('{hash}') WHERE key = ?"),
                        &[legacy_key.into()],
                    )?
                }
                None => self.row(
                    &format!("SELECT repository FROM dolt_at_projects('{hash}') WHERE key = ?"),
                    &[project.into()],
                )?,
            }
            .and_then(|row| Cells(&row).opt_text(0));
            let Some(repository) = repository else {
                break;
            };
            match &bound {
                None => bound = Some(repository),
                Some(current) if *current != repository => break,
                Some(_) => {}
            }
            since = Some(cells.int(0));
        }
        Ok(since)
    }

    fn migration_v6_hash<'a>(
        &self,
        cache: &'a mut Option<Option<String>>,
    ) -> Result<Option<&'a str>, StoreError> {
        if cache.is_none() {
            let where_v6 = migration_where(6);
            let found = self
                .row(
                    &format!(
                        "SELECT hash FROM commit_index WHERE {where_v6} ORDER BY seq DESC LIMIT 1"
                    ),
                    &[],
                )?
                .map(|row| Cells(&row).text(0));
            *cache = Some(found);
        }
        Ok(cache.as_ref().and_then(Option::as_deref))
    }

    fn legacy_project_key(
        &self,
        project_id: i64,
        m6_hash: &mut Option<Option<String>>,
    ) -> Result<String, StoreError> {
        if let Some(hash) = self.migration_v6_hash(m6_hash)?
            && let Some(row) = self.row(
                &format!("SELECT key FROM dolt_at_projects('{hash}') WHERE id = ?"),
                &[project_id.into()],
            )?
        {
            return Ok(Cells(&row).text(0));
        }
        Ok(self.live_project_key(project_id)?.unwrap_or_default())
    }

    fn legacy_issue_id(
        &self,
        issue_id: i64,
        m6_hash: &mut Option<Option<String>>,
    ) -> Result<String, StoreError> {
        if let Some(row) = self.row(
            "SELECT project_id, number FROM issues WHERE id = ?",
            &[issue_id.into()],
        )? {
            let cells = Cells(&row);
            let key = self.legacy_project_key(cells.int(0), m6_hash)?;
            return Ok(format!("{key}-{}", cells.int(1)));
        }
        Ok(self.live_issue_display_id(issue_id)?.unwrap_or_default())
    }

    pub(crate) fn v6_issue_field_names(
        &self,
        parent: &str,
        hash: &str,
        id: i64,
    ) -> Result<Vec<String>, StoreError> {
        let mut names = Vec::new();
        for change in self.v6_issue_fields(parent, hash, id)? {
            if !names.contains(&change.field) {
                names.push(change.field);
            }
        }
        Ok(names)
    }

    fn v6_issue_fields(
        &self,
        parent: &str,
        hash: &str,
        id: i64,
    ) -> Result<Vec<FieldChange>, StoreError> {
        let refs = || vec![Value::from(parent), Value::from(hash), Value::from(id)];
        let mut columns: Vec<&str> = V6_ISSUE_FIELDS
            .iter()
            .map(|(column, _, _)| *column)
            .collect();
        columns.extend(CLAIM_COLUMNS);
        let selected: Vec<String> = columns
            .iter()
            .flat_map(|column| [format!("from_{column}"), format!("to_{column}")])
            .collect();
        let sql = format!(
            "SELECT diff_type, {} FROM dolt_diff_issues(?1, ?2) WHERE to_id = ?3 OR from_id = ?3",
            selected.join(", ")
        );
        let mut fields = Vec::new();
        let mut existed_before = true;
        if let Some(row) = self.row(&sql, &refs())? {
            let cells = Cells(&row);
            existed_before = cells.text(0) != "added";
            for (index, (_, field, shape)) in V6_ISSUE_FIELDS.iter().enumerate() {
                let before = self.render_value(parent, &cells.value(1 + 2 * index), *shape)?;
                let after = self.render_value(hash, &cells.value(2 + 2 * index), *shape)?;
                if before != after {
                    fields.push(FieldChange {
                        field: (*field).to_owned(),
                        before,
                        after,
                    });
                }
            }
            let claim_at = 1 + 2 * V6_ISSUE_FIELDS.len();
            if let Some(change) = Self::claim_change(&cells, claim_at) {
                fields.push(change);
            }
        }
        fields.extend(self.v6_label_change(parent, hash, id, existed_before)?);
        fields.extend(self.v6_notes_added(parent, hash, id)?);
        fields.extend(self.v6_source_changes(parent, hash, id)?);
        fields.extend(self.v6_links_change(parent, hash, id)?);
        fields.extend(self.v6_relation_changes(parent, hash, id)?);
        Ok(fields)
    }

    fn legacy_issue_fields(
        &self,
        parent: &str,
        hash: &str,
        id: &str,
    ) -> Result<Vec<FieldChange>, StoreError> {
        let before_row = self.legacy_issue_row(parent, id)?;
        let after_row = self.legacy_issue_row(hash, id)?;
        let existed_before = before_row.is_some();
        let mut fields =
            diff_snapshot_rows(LEGACY_ISSUE_FIELDS, before_row.as_ref(), after_row.as_ref());
        let claim_at = LEGACY_ISSUE_FIELDS.len();
        let claim_of = |row: Option<&Row>| {
            row.and_then(|row| {
                let cells = Cells(row);
                render_claim(
                    cells.opt_text(claim_at),
                    cells.opt_text(claim_at + 1),
                    cells.opt_text(claim_at + 2),
                    cells.opt_text(claim_at + 3),
                )
            })
        };
        if let Some(change) =
            claim_field_change(claim_of(before_row.as_ref()), claim_of(after_row.as_ref()))
        {
            fields.push(change);
        }
        fields.extend(self.label_change(parent, hash, id, existed_before)?);
        fields.extend(self.notes_added(parent, hash, id)?);
        fields.extend(self.source_changes(parent, hash, id)?);
        fields.extend(self.links_change(parent, hash, id)?);
        fields.extend(self.relation_changes(parent, hash, id)?);
        Ok(fields)
    }

    fn legacy_issue_row(&self, commit: &str, id: &str) -> Result<Option<Row>, StoreError> {
        if !self.has_snapshot_table(commit, "issues")? {
            return Ok(None);
        }
        let mut columns: Vec<&str> = LEGACY_ISSUE_FIELDS
            .iter()
            .map(|(column, _, _)| *column)
            .collect();
        columns.extend(CLAIM_COLUMNS);
        self.row(
            &format!(
                "SELECT {} FROM dolt_at_issues('{commit}') WHERE id = ?",
                columns.join(", ")
            ),
            &[id.into()],
        )
    }

    fn claim_change(cells: &Cells<'_>, claim_at: usize) -> Option<FieldChange> {
        let claim = |offset: usize| {
            let value = |column: usize| cells.opt_text(claim_at + 2 * column + offset);
            render_claim(value(0), value(1), value(2), value(3))
        };
        claim_field_change(claim(0), claim(1))
    }

    fn render_value(
        &self,
        commit: &str,
        value: &Value,
        shape: Shape,
    ) -> Result<Option<String>, StoreError> {
        match (value, shape) {
            (Value::Null, _) => Ok(None),
            (Value::Integer(project_id), Shape::ProjectId) => {
                let key = match self.live_project_key(*project_id)? {
                    Some(key) => key,
                    None => self
                        .row(
                            &format!("SELECT key FROM dolt_at_projects('{commit}') WHERE id = ?"),
                            &[(*project_id).into()],
                        )?
                        .map(|row| Cells(&row).text(0))
                        .unwrap_or_default(),
                };
                Ok(Some(json::string(&key)))
            }
            (Value::Integer(issue_id), Shape::IssueId) => Ok(Some(json::string(
                &self.v6_issue_display(commit, *issue_id)?,
            ))),
            _ => Ok(render(value, shape)),
        }
    }

    fn v6_issue_display(&self, commit: &str, issue_id: i64) -> Result<String, StoreError> {
        if let Some(display) = self.live_issue_display_id(issue_id)? {
            return Ok(display);
        }
        Ok(self
            .row(
                &format!(
                    "SELECT p.key || '-' || i.number FROM dolt_at_issues('{commit}') i \
                     JOIN dolt_at_projects('{commit}') p ON p.id = i.project_id WHERE i.id = ?"
                ),
                &[issue_id.into()],
            )?
            .map(|row| Cells(&row).text(0))
            .unwrap_or_default())
    }

    fn v6_label_change(
        &self,
        parent: &str,
        hash: &str,
        id: i64,
        existed_before: bool,
    ) -> Result<Option<FieldChange>, StoreError> {
        let rows = self.rows(
            "SELECT from_label, to_label FROM dolt_diff_labels(?1, ?2) \
             WHERE to_issue_id = ?3 OR from_issue_id = ?3",
            &[parent.into(), hash.into(), id.into()],
        )?;
        if rows.is_empty() {
            return Ok(None);
        }
        let after: BTreeSet<String> = self
            .rows(
                &format!("SELECT label FROM dolt_at_labels('{hash}') WHERE issue_id = ?"),
                &[id.into()],
            )?
            .iter()
            .map(|row| Cells(row).text(0))
            .collect();
        Ok(Some(labels_field_change(rows, after, existed_before)))
    }

    fn label_change(
        &self,
        parent: &str,
        hash: &str,
        id: &str,
        existed_before: bool,
    ) -> Result<Option<FieldChange>, StoreError> {
        let labels_at = |commit: &str| -> Result<BTreeSet<String>, StoreError> {
            if !self.has_snapshot_table(commit, "labels")? {
                return Ok(BTreeSet::new());
            }
            let rows = self.rows(
                &format!("SELECT label FROM dolt_at_labels('{commit}') WHERE issue = ?"),
                &[id.into()],
            )?;
            Ok(rows.iter().map(|row| Cells(row).text(0)).collect())
        };
        let before = labels_at(parent)?;
        let after = labels_at(hash)?;
        Ok((before != after).then(|| make_labels_field_change(before, after, existed_before)))
    }

    fn v6_notes_added(
        &self,
        parent: &str,
        hash: &str,
        id: i64,
    ) -> Result<Vec<FieldChange>, StoreError> {
        let rows = match self.rows(
            "SELECT to_text FROM dolt_diff_notes(?1, ?2) \
             WHERE to_issue_id = ?3 AND diff_type = 'added' ORDER BY to_number",
            &[parent.into(), hash.into(), id.into()],
        ) {
            Err(error) if error.is_missing_table("notes") => return Ok(Vec::new()),
            rows => rows?,
        };
        Ok(notes_field_changes(&rows))
    }

    fn notes_added(
        &self,
        parent: &str,
        hash: &str,
        id: &str,
    ) -> Result<Vec<FieldChange>, StoreError> {
        if !self.has_snapshot_table(hash, "notes")? {
            return Ok(Vec::new());
        }
        let before_max = if !self.has_snapshot_table(parent, "notes")? {
            0
        } else {
            self.row(
                &format!(
                    "SELECT coalesce(max(number), 0) FROM dolt_at_notes('{parent}') WHERE issue = ?"
                ),
                &[id.into()],
            )?
            .map(|row| Cells(&row).int(0))
            .unwrap_or(0)
        };
        let rows = self.rows(
            &format!(
                "SELECT text FROM dolt_at_notes('{hash}') \
                 WHERE issue = ? AND number > ? ORDER BY number"
            ),
            &[id.into(), before_max.into()],
        )?;
        Ok(notes_field_changes(&rows))
    }

    fn v6_source_changes(
        &self,
        parent: &str,
        hash: &str,
        id: i64,
    ) -> Result<Vec<FieldChange>, StoreError> {
        let rows = match self.rows(
            "SELECT to_name, to_key FROM dolt_diff_sources(?1, ?2) \
             WHERE to_issue_id = ?3 AND diff_type = 'added'",
            &[parent.into(), hash.into(), id.into()],
        ) {
            Err(error) if error.is_missing_table("sources") => return Ok(Vec::new()),
            rows => rows?,
        };
        Ok(source_field_changes(&rows))
    }

    fn source_changes(
        &self,
        parent: &str,
        hash: &str,
        id: &str,
    ) -> Result<Vec<FieldChange>, StoreError> {
        if !self.has_snapshot_table(hash, "sources")? {
            return Ok(Vec::new());
        }
        let existed = self.has_snapshot_table(parent, "sources")?
            && self
                .row(
                    &format!("SELECT 1 FROM dolt_at_sources('{parent}') WHERE issue = ?"),
                    &[id.into()],
                )?
                .is_some();
        if existed {
            return Ok(Vec::new());
        }
        let rows = self.rows(
            &format!(
                "SELECT coalesce(name, ''), key FROM dolt_at_sources('{hash}') WHERE issue = ?"
            ),
            &[id.into()],
        )?;
        Ok(source_field_changes(&rows))
    }

    fn v6_links_change(
        &self,
        parent: &str,
        hash: &str,
        id: i64,
    ) -> Result<Option<FieldChange>, StoreError> {
        let changed = match self.row(
            "SELECT 1 FROM dolt_diff_imported_links(?1, ?2) WHERE to_issue_id = ?3 OR from_issue_id = ?3",
            &[parent.into(), hash.into(), id.into()],
        ) {
            Err(error) if error.is_missing_table("imported_links") => return Ok(None),
            row => row?.is_some(),
        };
        if !changed {
            return Ok(None);
        }
        let links_at = |commit: &str| -> Result<Option<String>, StoreError> {
            let rows = match self.rows(
                &format!(
                    "SELECT kind, id FROM dolt_at_imported_links('{commit}') \
                     WHERE issue_id = ? ORDER BY kind, id"
                ),
                &[id.into()],
            ) {
                Err(error) if error.is_missing_table("imported_links") => Vec::new(),
                rows => rows?,
            };
            Ok(render_links(&rows))
        };
        Ok(Some(FieldChange {
            field: "links".into(),
            before: links_at(parent)?,
            after: links_at(hash)?,
        }))
    }

    fn links_change(
        &self,
        parent: &str,
        hash: &str,
        id: &str,
    ) -> Result<Option<FieldChange>, StoreError> {
        let links_at = |commit: &str| -> Result<Option<String>, StoreError> {
            if !self.has_snapshot_table(commit, "imported_links")? {
                return Ok(None);
            }
            let rows = self.rows(
                &format!(
                    "SELECT kind, id FROM dolt_at_imported_links('{commit}') \
                     WHERE issue = ? ORDER BY kind, id"
                ),
                &[id.into()],
            )?;
            Ok(render_links(&rows))
        };
        let before = links_at(parent)?;
        let after = links_at(hash)?;
        Ok((before != after).then_some(FieldChange {
            field: "links".into(),
            before,
            after,
        }))
    }

    fn v6_relation_changes(
        &self,
        parent: &str,
        hash: &str,
        id: i64,
    ) -> Result<Vec<FieldChange>, StoreError> {
        let rows = self.rows(
            "SELECT from_source_id, from_kind, from_target_id, to_source_id, to_kind, to_target_id \
             FROM dolt_diff_relations(?1, ?2) \
             WHERE to_source_id = ?3 OR to_target_id = ?3 OR from_source_id = ?3 OR from_target_id = ?3",
            &[parent.into(), hash.into(), id.into()],
        )?;
        let relation =
            |cells: &Cells<'_>, at: usize, commit: &str| -> Result<Option<String>, StoreError> {
                let Value::Integer(source_id) = cells.value(at) else {
                    return Ok(None);
                };
                let kind = cells.text(at + 1);
                let target_id = cells.int(at + 2);
                let (direction, other_id) = if source_id == id {
                    ("outgoing", target_id)
                } else {
                    ("incoming", source_id)
                };
                let other = self.v6_issue_display(commit, other_id)?;
                Ok(Some(relation_value(&kind, direction, &other)))
            };
        rows.iter()
            .map(|row| {
                let cells = Cells(row);
                Ok(FieldChange {
                    field: "relations".into(),
                    before: relation(&cells, 0, parent)?,
                    after: relation(&cells, 3, hash)?,
                })
            })
            .collect()
    }

    fn relation_changes(
        &self,
        parent: &str,
        hash: &str,
        id: &str,
    ) -> Result<Vec<FieldChange>, StoreError> {
        let relations_at =
            |commit: &str| -> Result<BTreeSet<(String, String, String)>, StoreError> {
                if !self.has_snapshot_table(commit, "relations")? {
                    return Ok(BTreeSet::new());
                }
                let rows = self.rows(
                    &format!(
                        "SELECT source, kind, target FROM dolt_at_relations('{commit}') \
                     WHERE source = ? OR target = ?"
                    ),
                    &[id.into(), id.into()],
                )?;
                Ok(rows
                    .iter()
                    .map(|row| {
                        let cells = Cells(row);
                        (cells.text(0), cells.text(1), cells.text(2))
                    })
                    .collect())
            };
        let before = relations_at(parent)?;
        let after = relations_at(hash)?;
        let render_rel = |(source, kind, target): &(String, String, String)| {
            let (direction, other) = if source == id {
                ("outgoing", target)
            } else {
                ("incoming", source)
            };
            relation_value(kind, direction, other)
        };
        let mut changes = Vec::new();
        for added in after.difference(&before) {
            changes.push(FieldChange {
                field: "relations".into(),
                before: None,
                after: Some(render_rel(added)),
            });
        }
        for removed in before.difference(&after) {
            changes.push(FieldChange {
                field: "relations".into(),
                before: Some(render_rel(removed)),
                after: None,
            });
        }
        Ok(changes)
    }

    fn v6_project_fields(
        &self,
        parent: &str,
        hash: &str,
        project_id: i64,
    ) -> Result<Vec<FieldChange>, StoreError> {
        let selected: Vec<String> = V6_PROJECT_FIELDS
            .iter()
            .flat_map(|(column, _, _)| [format!("from_{column}"), format!("to_{column}")])
            .collect();
        let sql = format!(
            "SELECT {} FROM dolt_diff_projects(?1, ?2) WHERE to_id = ?3 OR from_id = ?3",
            selected.join(", ")
        );
        let mut fields = Vec::new();
        if let Some(row) = self.row(&sql, &[parent.into(), hash.into(), project_id.into()])? {
            let cells = Cells(&row);
            for (index, (_, field, shape)) in V6_PROJECT_FIELDS.iter().enumerate() {
                let before = render(&cells.value(2 * index), *shape);
                let after = render(&cells.value(1 + 2 * index), *shape);
                if before != after {
                    fields.push(FieldChange {
                        field: (*field).to_owned(),
                        before,
                        after,
                    });
                }
            }
        }
        let before = self.workflow_at(parent, true, project_id.into())?;
        let after = self.workflow_at(hash, true, project_id.into())?;
        if before != after {
            fields.push(FieldChange {
                field: "workflow".into(),
                before,
                after,
            });
        }
        Ok(fields)
    }

    fn legacy_project_fields(
        &self,
        parent: &str,
        hash: &str,
        key: &str,
    ) -> Result<Vec<FieldChange>, StoreError> {
        let columns: Vec<&str> = LEGACY_PROJECT_FIELDS
            .iter()
            .map(|(column, _, _)| *column)
            .collect();
        let row_at = |commit: &str| -> Result<Option<Row>, StoreError> {
            if !self.has_snapshot_table(commit, "projects")? {
                return Ok(None);
            }
            self.row(
                &format!(
                    "SELECT {} FROM dolt_at_projects('{commit}') WHERE key = ?",
                    columns.join(", ")
                ),
                &[key.into()],
            )
        };
        let before_row = row_at(parent)?;
        let after_row = row_at(hash)?;
        let mut fields = diff_snapshot_rows(
            LEGACY_PROJECT_FIELDS,
            before_row.as_ref(),
            after_row.as_ref(),
        );
        let before = if !self.has_snapshot_table(parent, "projects")? {
            None
        } else {
            self.workflow_at(parent, false, key.into())?
        };
        let after = self.workflow_at(hash, false, key.into())?;
        if before != after {
            fields.push(FieldChange {
                field: "workflow".into(),
                before,
                after,
            });
        }
        Ok(fields)
    }

    fn workflow_at(
        &self,
        commit: &str,
        v6: bool,
        project: Value,
    ) -> Result<Option<String>, StoreError> {
        let (project_col, status_col) = if v6 {
            ("id", "project_id")
        } else {
            ("key", "project")
        };
        let moves = self.row(
            &format!("SELECT moves FROM dolt_at_projects('{commit}') WHERE {project_col} = ?"),
            std::slice::from_ref(&project),
        )?;
        let Some(moves) = moves.and_then(|row| Cells(&row).opt_text(0)) else {
            return Ok(None);
        };
        let status_rows = self.rows(
            &format!(
                "SELECT key, name, category FROM dolt_at_statuses('{commit}') \
                 WHERE {status_col} = ? ORDER BY position"
            ),
            &[project],
        )?;
        Ok(Some(render_workflow(&moves, &status_rows)))
    }
}

fn change_from_entry(entry: Entry, has_issue: bool, fields: Vec<FieldChange>) -> Change {
    Change {
        commit: entry.hash,
        at: entry.message.at,
        author: entry.message.actor,
        operation: entry.message.operation,
        reason: entry.message.reason,
        branch: entry.message.branch,
        worktree: entry.message.worktree,
        project: entry.project,
        issue: has_issue.then_some(entry.issue),
        fields,
    }
}

fn diff_snapshot_rows(
    fields: &[(&str, &str, Shape)],
    before_row: Option<&Row>,
    after_row: Option<&Row>,
) -> Vec<FieldChange> {
    let mut changes = Vec::new();
    for (index, (_, field, shape)) in fields.iter().enumerate() {
        let before = before_row.and_then(|row| render(&Cells(row).value(index), *shape));
        let after = after_row.and_then(|row| render(&Cells(row).value(index), *shape));
        if before != after {
            changes.push(FieldChange {
                field: (*field).to_owned(),
                before,
                after,
            });
        }
    }
    changes
}

fn render_claim(
    holder: Option<String>,
    branch: Option<String>,
    worktree: Option<String>,
    since: Option<String>,
) -> Option<String> {
    holder.map(|holder| {
        let holder: serde_json::Value =
            serde_json::from_str(&holder).unwrap_or(serde_json::Value::Null);
        json::text(&json!({
            "holder": holder,
            "branch": branch,
            "worktree": worktree,
            "since": since,
        }))
    })
}

fn claim_field_change(before: Option<String>, after: Option<String>) -> Option<FieldChange> {
    (before != after).then(|| FieldChange {
        field: "claim".into(),
        before,
        after,
    })
}

fn make_labels_field_change(
    before: BTreeSet<String>,
    after: BTreeSet<String>,
    existed_before: bool,
) -> FieldChange {
    let list = |labels: BTreeSet<String>| {
        serde_json::Value::from(labels.into_iter().collect::<Vec<_>>()).to_string()
    };
    FieldChange {
        field: "labels".into(),
        before: existed_before.then(|| list(before)),
        after: Some(list(after)),
    }
}

fn labels_field_change(
    rows: Vec<Row>,
    after: BTreeSet<String>,
    existed_before: bool,
) -> FieldChange {
    let mut before = after.clone();
    for row in &rows {
        let cells = Cells(row);
        if let Some(added) = cells.opt_text(1) {
            before.remove(&added);
        }
        if let Some(removed) = cells.opt_text(0) {
            before.insert(removed);
        }
    }
    make_labels_field_change(before, after, existed_before)
}

fn notes_field_changes(rows: &[Row]) -> Vec<FieldChange> {
    rows.iter()
        .map(|row| FieldChange {
            field: "notes".into(),
            before: None,
            after: Some(json::string(&Cells(row).text(0))),
        })
        .collect()
}

fn source_field_changes(rows: &[Row]) -> Vec<FieldChange> {
    rows.iter()
        .map(|row| {
            let cells = Cells(row);
            FieldChange {
                field: "source".into(),
                before: None,
                after: Some(json::text(
                    &json!({ "name": cells.text(0), "key": cells.text(1) }),
                )),
            }
        })
        .collect()
}

fn render_links(rows: &[Row]) -> Option<String> {
    let links: Vec<serde_json::Value> = rows
        .iter()
        .map(|row| {
            let cells = Cells(row);
            json!({ "kind": cells.text(0), "id": cells.text(1) })
        })
        .collect();
    (!links.is_empty()).then(|| json::text(&serde_json::Value::from(links)))
}

fn render_workflow(moves: &str, status_rows: &[Row]) -> String {
    let statuses: Vec<serde_json::Value> = status_rows
        .iter()
        .map(|row| {
            let cells = Cells(row);
            json!({ "key": cells.text(0), "name": cells.text(1), "category": cells.text(2) })
        })
        .collect();
    let moves: serde_json::Value = serde_json::from_str(moves).unwrap_or(serde_json::Value::Null);
    json::text(&json!({ "statuses": statuses, "moves": moves }))
}

fn render(value: &Value, shape: Shape) -> Option<String> {
    match (value, shape) {
        (Value::Null, _) => None,
        (Value::Text(text), Shape::Json) => Some(text.clone()),
        (Value::Text(text), _) => Some(json::string(text)),
        (Value::Integer(number), _) => Some(number.to_string()),
        (Value::Real(number), _) => Some(serde_json::Value::from(*number).to_string()),
        (Value::Blob(_), _) => None,
    }
}

fn entry_from_v6_row(row: &Row) -> Result<Entry, StoreError> {
    let cells = Cells(row);
    Ok(Entry {
        seq: cells.int(0),
        project_id: cells.int(1),
        issue_id: cells.int(2),
        project: cells.text(3),
        issue: cells.text(4),
        hash: cells.text(5),
        parent: cells.text(6),
        message: Message::decode(&cells.text(7))?,
    })
}

fn entry_from_row(row: &Row) -> Result<Entry, StoreError> {
    let cells = Cells(row);
    Ok(Entry {
        seq: cells.int(0),
        project_id: 0,
        issue_id: 0,
        project: cells.text(1),
        issue: cells.text(2),
        hash: cells.text(3),
        parent: cells.text(4),
        message: Message::decode(&cells.text(5))?,
    })
}

fn split_history_cursor(cursor: &str) -> Result<(i64, &str, &str), StoreError> {
    let mut parts = cursor.splitn(4, ':');
    let (Some("h"), Some(seq), Some(project), Some(issue)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(StoreError::BadCursor);
    };
    let seq: i64 = seq.parse().map_err(|_| StoreError::BadCursor)?;
    Ok((seq, project, issue))
}

fn parse_history_cursor_v6(cursor: &str) -> Result<(i64, i64, i64), StoreError> {
    let (seq, project, issue) = split_history_cursor(cursor)?;
    let project_id: i64 = project.parse().map_err(|_| StoreError::BadCursor)?;
    let issue_id: i64 = issue.parse().map_err(|_| StoreError::BadCursor)?;
    Ok((seq, project_id, issue_id))
}

fn relation_value(kind: &str, direction: &str, other: &str) -> String {
    json::text(&json!({ "kind": kind, "direction": direction, "issue": other }))
}

fn parse_history_cursor(cursor: &str) -> Result<(i64, String, String), StoreError> {
    let (seq, project, issue) = split_history_cursor(cursor)?;
    if project.is_empty() {
        return Err(StoreError::BadCursor);
    }
    Ok((seq, project.to_owned(), issue.to_owned()))
}
