use super::engine::{Cells, query, query_one};
use super::error::StoreError;
use super::migrate::schema_version;
use super::types::{
    AsOf, Claim, ClaimFilter, ColumnFilter, Direction, Graph, HolderSession, ImportedLink,
    IssueColumn, IssueFilter, IssueRecord, KeyOwner, KeyedIssue, Link, NoteRecord, Page, Project,
    RelationRecord, SourceRecord, WaitNode, Workflow, WorkflowStatus,
};
use doltlite::{Connection, Row, Value};

pub struct View<'c> {
    pub(crate) connection: &'c Connection,
    at: Option<At>,
    v6: bool,
    v7: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct At {
    pub(crate) hash: String,
    pub(crate) seq: i64,
    pub(crate) v6: bool,
    pub(crate) v7: bool,
}

const LEGACY_ISSUE_COLUMNS: &str = "i.id, i.project, i.number, i.title, i.status, s.category, i.priority, \
     i.assignee, i.parent, i.milestone, i.sort_order, i.due, i.description, \
     i.acceptance, i.evidence, i.claim_holder, i.claim_branch, \
     i.claim_worktree, i.claim_since, i.revision, i.created_by, i.created_at, i.updated_at, \
     0, 0";

const V6_ISSUE_COLUMNS: &str = "p.key || '-' || i.number, p.key, i.number, i.title, i.status, s.category, i.priority, \
     i.assignee, CASE WHEN p_par.key IS NOT NULL THEN p_par.key || '-' || par.number ELSE NULL END, \
     i.milestone, i.sort_order, i.due, i.description, i.acceptance, i.evidence, i.claim_holder, \
     i.claim_branch, i.claim_worktree, i.claim_since, i.revision, i.created_by, i.created_at, \
     i.updated_at, i.id, i.project_id";

pub(crate) fn migration_where(version: usize) -> String {
    let prefix = format!("schema version {version}:");
    let len = prefix.len();
    format!(
        "substr(message, 1, 15) = 'store.migrate' || char(10, 10) \
         AND json_extract(substr(message, 16), '$.operation') = 'store.migrate' \
         AND substr(json_extract(substr(message, 16), '$.reason'), 1, {len}) = '{prefix}'"
    )
}

pub(crate) fn is_schema_crossing(operation: &str, reason: Option<&str>) -> bool {
    operation == "store.migrate"
        && reason.is_some_and(|reason| {
            reason.starts_with("schema version 6:") || reason.starts_with("schema version 7:")
        })
}

pub(crate) fn commit_is_v6(connection: &Connection, hash: &str) -> bool {
    commit_is_at_least(connection, hash, 6)
}

pub(crate) fn commit_is_v7(connection: &Connection, hash: &str) -> bool {
    commit_is_at_least(connection, hash, 7)
}

fn commit_is_at_least(connection: &Connection, hash: &str, version: usize) -> bool {
    let Ok(true) = schema_version(connection).map(|current| current >= version as i64) else {
        return false;
    };
    let where_clause = migration_where(version);
    let migration_seq = query_one(
        connection,
        &format!("SELECT seq FROM commit_index WHERE {where_clause} ORDER BY seq ASC LIMIT 1"),
        &[],
    )
    .ok()
    .flatten()
    .map(|row| Cells(&row).int(0));
    let Some(migration_seq) = migration_seq else {
        return false;
    };
    match query_one(
        connection,
        "SELECT seq FROM commit_index WHERE hash = ?",
        &[hash.into()],
    )
    .ok()
    .flatten()
    .map(|row| Cells(&row).int(0))
    {
        Some(seq) => seq >= migration_seq,
        None => true,
    }
}

impl<'c> View<'c> {
    pub(crate) fn now(connection: &'c Connection) -> View<'c> {
        let version = schema_version(connection).unwrap_or(0);
        View {
            connection,
            at: None,
            v6: version >= 6,
            v7: version >= 7,
        }
    }

    pub(crate) fn at_hash(connection: &'c Connection, hash: &str, v6: bool, v7: bool) -> View<'c> {
        View {
            connection,
            at: Some(At {
                hash: hash.to_owned(),
                seq: 0,
                v6,
                v7,
            }),
            v6,
            v7,
        }
    }

    pub(crate) fn resolve(
        connection: &'c Connection,
        as_of: &AsOf,
    ) -> Result<View<'c>, StoreError> {
        let at = match as_of {
            AsOf::Now => last_indexed_when_behind_head(connection)?,
            AsOf::Commit(prefix) => Some(commit_with_prefix(connection, prefix)?),
            AsOf::Time(time) => Some(commit_at_time(connection, time)?),
        };
        let (v6, v7) = match &at {
            None => {
                let version = schema_version(connection)?;
                (version >= 6, version >= 7)
            }
            Some(at) => (at.v6, at.v7),
        };
        Ok(View {
            connection,
            at,
            v6,
            v7,
        })
    }

    pub(crate) fn is_v6(&self) -> bool {
        self.v6
    }

    pub(crate) fn is_v7(&self) -> bool {
        self.v7
    }

    pub fn commit(&self) -> Option<&str> {
        self.at.as_ref().map(|at| at.hash.as_str())
    }

    pub(crate) fn bound(&self) -> Option<i64> {
        self.at.as_ref().map(|at| at.seq)
    }

    pub(crate) fn table(&self, name: &str) -> String {
        match &self.at {
            None => name.to_owned(),
            Some(at) => format!("dolt_at_{name}('{}')", at.hash),
        }
    }

    pub(crate) fn rows(&self, sql: &str, params: &[Value]) -> Result<Vec<Row>, StoreError> {
        query(self.connection, sql, params)
    }

    pub(crate) fn row(&self, sql: &str, params: &[Value]) -> Result<Option<Row>, StoreError> {
        query_one(self.connection, sql, params)
    }

    pub(crate) fn has_snapshot_table(&self, commit: &str, table: &str) -> Result<bool, StoreError> {
        if commit.is_empty() {
            return Ok(false);
        }
        match self.row(
            &format!("SELECT 1 FROM dolt_at_{table}('{commit}') LIMIT 1"),
            &[],
        ) {
            Ok(_) => Ok(true),
            Err(error) if error.is_missing_table(table) => Ok(false),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn resolve_project_id(&self, key: &str) -> Result<Option<i64>, StoreError> {
        if !self.v6 {
            return Ok(None);
        }
        let projects = self.table("projects");
        let old_keys = self.table("project_old_keys");
        if let Some(id) = self.project_id_in(&projects, &old_keys, key)? {
            return Ok(Some(id));
        }
        if self.at.is_some() {
            return self.project_id_in("projects", "project_old_keys", key);
        }
        Ok(None)
    }

    fn project_id_in(
        &self,
        projects: &str,
        old_keys: &str,
        key: &str,
    ) -> Result<Option<i64>, StoreError> {
        if let Some(row) = self.row(
            &format!("SELECT id FROM {projects} WHERE key = ?"),
            &[key.into()],
        )? {
            return Ok(Some(Cells(&row).int(0)));
        }
        match self.row(
            &format!("SELECT project_id FROM {old_keys} WHERE key = ?"),
            &[key.into()],
        ) {
            Ok(Some(row)) => Ok(Some(Cells(&row).int(0))),
            Ok(None) => Ok(None),
            Err(error) if error.is_missing_table("project_old_keys") => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub(crate) fn resolve_live_project_id(&self, key: &str) -> Result<Option<i64>, StoreError> {
        self.project_id_in("projects", "project_old_keys", key)
    }

    pub(crate) fn resolve_issue_id(&self, id: &str) -> Result<Option<i64>, StoreError> {
        if !self.v6 {
            return Ok(None);
        }
        self.resolve_issue_id_scoped(false, id)
    }

    pub(crate) fn resolve_live_issue_id(&self, id: &str) -> Result<Option<i64>, StoreError> {
        self.resolve_issue_id_scoped(true, id)
    }

    fn resolve_issue_id_scoped(&self, live: bool, id: &str) -> Result<Option<i64>, StoreError> {
        let Some((key, number)) = parse_issue_key_number(id) else {
            return Ok(None);
        };
        let project_id = if live {
            self.resolve_live_project_id(key)?
        } else {
            self.resolve_project_id(key)?
        };
        let Some(project_id) = project_id else {
            return Ok(None);
        };
        let table = if live {
            "issues".to_owned()
        } else {
            self.table("issues")
        };
        self.issue_id_in(&table, project_id, number)
    }

    fn issue_id_in(
        &self,
        issues_table: &str,
        project_id: i64,
        number: i64,
    ) -> Result<Option<i64>, StoreError> {
        let sql = format!("SELECT id FROM {issues_table} WHERE project_id = ? AND number = ?");
        Ok(self
            .row(&sql, &[project_id.into(), number.into()])?
            .map(|row| Cells(&row).int(0)))
    }

    pub fn key_owner(&self, key: &str) -> Result<Option<KeyOwner>, StoreError> {
        if let Some(row) = self.row("SELECT id, key FROM projects WHERE key = ?", &[key.into()])? {
            let cells = Cells(&row);
            return Ok(Some(KeyOwner {
                project_id: cells.int(0),
                current_key: cells.text(1),
                is_current: true,
            }));
        }
        Ok(self
            .row(
                "SELECT p.id, p.key FROM project_old_keys ok \
                 JOIN projects p ON p.id = ok.project_id WHERE ok.key = ?",
                &[key.into()],
            )?
            .map(|row| {
                let cells = Cells(&row);
                KeyOwner {
                    project_id: cells.int(0),
                    current_key: cells.text(1),
                    is_current: false,
                }
            }))
    }

    pub(crate) fn project_key(&self, project_id: i64) -> Result<Option<String>, StoreError> {
        self.project_key_in(&self.table("projects"), project_id)
    }

    pub(crate) fn live_project_key(&self, project_id: i64) -> Result<Option<String>, StoreError> {
        self.project_key_in("projects", project_id)
    }

    fn project_key_in(
        &self,
        projects: &str,
        project_id: i64,
    ) -> Result<Option<String>, StoreError> {
        let sql = format!("SELECT key FROM {projects} WHERE id = ?");
        Ok(self
            .row(&sql, &[project_id.into()])?
            .map(|row| Cells(&row).text(0)))
    }

    pub(crate) fn live_issue_display_id(
        &self,
        issue_id: i64,
    ) -> Result<Option<String>, StoreError> {
        Ok(self
            .row(
                "SELECT p.key || '-' || i.number FROM issues i \
                 JOIN projects p ON p.id = i.project_id WHERE i.id = ?",
                &[issue_id.into()],
            )?
            .map(|row| Cells(&row).text(0)))
    }

    pub fn project(&self, key: &str) -> Result<Option<Project>, StoreError> {
        if !self.v6 {
            return self
                .projects_where("p.key = ?", &[key.into()])
                .map(|projects| projects.into_iter().next());
        }
        let Some(project_id) = self.resolve_project_id(key)? else {
            return Ok(None);
        };
        self.project_by_id(project_id)
    }

    pub(crate) fn project_by_id(&self, project_id: i64) -> Result<Option<Project>, StoreError> {
        self.projects_where("p.id = ?", &[project_id.into()])
            .map(|projects| projects.into_iter().next())
    }

    pub fn project_by_repository(&self, repository: &str) -> Result<Option<Project>, StoreError> {
        self.projects_where("p.repository = ?", &[repository.into()])
            .map(|projects| projects.into_iter().next())
    }

    pub fn projects(&self) -> Result<Vec<Project>, StoreError> {
        self.projects_where("1", &[])
    }

    fn projects_where(
        &self,
        condition: &str,
        params: &[Value],
    ) -> Result<Vec<Project>, StoreError> {
        let columns = if self.v6 {
            "p.key, p.name, p.repository, p.default_branch, p.extra, p.moves, p.id"
        } else {
            "p.key, p.name, p.repository, p.default_branch, p.extra, p.moves, 0"
        };
        let sql = format!(
            "SELECT {columns} FROM {} p WHERE {condition} ORDER BY p.key",
            self.table("projects")
        );
        self.rows(&sql, params)?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                let key = cells.text(0);
                let id = cells.int(6);
                let (statuses, old_keys) = if self.v6 {
                    (self.statuses_by_id(id)?, self.old_keys(id)?)
                } else {
                    (self.legacy_statuses(&key)?, Vec::new())
                };
                Ok(Project {
                    id,
                    workflow: Workflow {
                        statuses,
                        moves: cells.text(5),
                    },
                    key,
                    old_keys,
                    name: cells.text(1),
                    repository: cells.opt_text(2),
                    default_branch: cells.text(3),
                    extra: cells.text(4),
                })
            })
            .collect()
    }

    fn old_keys(&self, project_id: i64) -> Result<Vec<String>, StoreError> {
        let sql = format!(
            "SELECT key FROM {} WHERE project_id = ? ORDER BY key",
            self.table("project_old_keys")
        );
        let rows = match self.rows(&sql, &[project_id.into()]) {
            Err(error) if error.is_missing_table("project_old_keys") => return Ok(Vec::new()),
            rows => rows?,
        };
        Ok(rows.iter().map(|row| Cells(row).text(0)).collect())
    }

    fn statuses_by_id(&self, project_id: i64) -> Result<Vec<WorkflowStatus>, StoreError> {
        let sql = format!(
            "SELECT key, name, category FROM {} WHERE project_id = ? ORDER BY position",
            self.table("statuses")
        );
        self.rows_to_statuses(&sql, &[project_id.into()])
    }

    fn legacy_statuses(&self, project: &str) -> Result<Vec<WorkflowStatus>, StoreError> {
        let sql = format!(
            "SELECT key, name, category FROM {} WHERE project = ? ORDER BY position",
            self.table("statuses")
        );
        self.rows_to_statuses(&sql, &[project.into()])
    }

    fn rows_to_statuses(
        &self,
        sql: &str,
        params: &[Value],
    ) -> Result<Vec<WorkflowStatus>, StoreError> {
        Ok(self
            .rows(sql, params)?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                WorkflowStatus {
                    key: cells.text(0),
                    name: cells.text(1),
                    category: cells.text(2),
                }
            })
            .collect())
    }

    fn issue_columns(&self) -> &'static str {
        if self.v6 {
            V6_ISSUE_COLUMNS
        } else {
            LEGACY_ISSUE_COLUMNS
        }
    }

    fn issue_source(&self) -> String {
        if self.v6 {
            let issues = self.table("issues");
            let projects = self.table("projects");
            let statuses = self.table("statuses");
            format!(
                "{issues} i JOIN {projects} p ON p.id = i.project_id \
                 LEFT JOIN {statuses} s ON s.project_id = i.project_id AND s.key = i.status \
                 LEFT JOIN {issues} par ON par.id = i.parent_id \
                 LEFT JOIN {projects} p_par ON p_par.id = par.project_id"
            )
        } else {
            format!(
                "{} i LEFT JOIN {} s ON s.project = i.project AND s.key = i.status",
                self.table("issues"),
                self.table("statuses")
            )
        }
    }

    pub fn issue(&self, id: &str) -> Result<Option<IssueRecord>, StoreError> {
        let param = if self.v6 {
            let Some(issue_id) = self.resolve_issue_id(id)? else {
                return Ok(None);
            };
            Value::from(issue_id)
        } else {
            Value::from(id)
        };
        let sql = format!(
            "SELECT {} FROM {} WHERE i.id = ?",
            self.issue_columns(),
            self.issue_source()
        );
        Ok(self.issues_from(self.rows(&sql, &[param])?)?.pop())
    }

    pub fn keyed_issue(&self, key: &str) -> Result<Option<KeyedIssue>, StoreError> {
        let sql = if self.v6 {
            format!(
                "SELECT p.key || '-' || i.number, i.client_request \
                 FROM {} i JOIN {} p ON p.id = i.project_id WHERE i.client_key = ?",
                self.table("issues"),
                self.table("projects")
            )
        } else {
            format!(
                "SELECT id, client_request FROM {} WHERE client_key = ?",
                self.table("issues")
            )
        };
        Ok(self.row(&sql, &[key.into()])?.map(|row| {
            let cells = Cells(&row);
            KeyedIssue {
                id: cells.text(0),
                request: cells.opt_text(1),
            }
        }))
    }

    pub fn issues(
        &self,
        filter: &IssueFilter,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<IssueRecord>, StoreError> {
        let mut conditions: Vec<String> = Vec::new();
        let mut params: Vec<Value> = Vec::new();
        if let Some(project) = &filter.project {
            if self.v6 {
                let project_id = self.resolve_project_id(project)?.unwrap_or(-1);
                conditions.push("i.project_id = ?".into());
                params.push(project_id.into());
            } else {
                conditions.push("i.project = ?".into());
                params.push(project.as_str().into());
            }
        }
        for column_filter in &filter.columns {
            conditions.push(self.column_condition(column_filter));
            params.push(self.column_filter_values(column_filter)?.into());
        }
        if let Some(assignee) = &filter.assignee {
            conditions.push("i.assignee = ?".into());
            params.push(super::json::canonical("assignee", assignee)?.into());
        }
        if let Some(milestone) = &filter.milestone {
            conditions.push("i.milestone = ?".into());
            params.push(milestone.as_str().into());
        }
        match &filter.claim {
            Some(ClaimFilter::Mine { key, session }) => match session {
                None => {
                    conditions.push("i.claim_key = ?".into());
                    params.push(key.as_str().into());
                }
                Some(HolderSession { harness, session }) => {
                    conditions.push(
                        "(i.claim_key = ? OR (json_extract(i.claim_holder, '$.session') = ? \
                         AND json_extract(i.claim_holder, '$.harness') = ? \
                         AND json_extract(i.claim_holder, '$.kind') = 'agent'))"
                            .into(),
                    );
                    params.push(key.as_str().into());
                    params.push(session.as_str().into());
                    params.push(harness.as_str().into());
                }
            },
            Some(ClaimFilter::Any) => conditions.push("i.claim_holder IS NOT NULL".into()),
            Some(ClaimFilter::Unclaimed) => conditions.push("i.claim_holder IS NULL".into()),
            None => {}
        }
        if let Some(source) = &filter.source {
            let issue_col = if self.v6 { "src.issue_id" } else { "src.issue" };
            conditions.push(format!(
                "EXISTS (SELECT 1 FROM {} src WHERE {issue_col} = i.id AND src.name = ?)",
                self.table("sources")
            ));
            params.push(source.as_str().into());
        }
        for word in filter.text.iter().flat_map(|text| text.split_whitespace()) {
            conditions.push(
                "(instr(lower(i.title), lower(?)) > 0 \
                 OR instr(lower(coalesce(i.description, '')), lower(?)) > 0)"
                    .into(),
            );
            params.push(word.into());
            params.push(word.into());
        }
        if let Some(cursor) = cursor {
            let (order, project, number) = parse_issue_cursor(cursor)?;
            let project_col = if self.v6 { "p.key" } else { "i.project" };
            conditions.push(format!(
                "(i.sort_order > ? OR (i.sort_order = ? AND ({project_col} > ? \
                 OR ({project_col} = ? AND i.number > ?))))"
            ));
            params.extend([
                order.into(),
                order.into(),
                project.as_str().into(),
                project.as_str().into(),
                number.into(),
            ]);
        }
        let condition = if conditions.is_empty() {
            "1".to_owned()
        } else {
            conditions.join(" AND ")
        };
        let order_project = if self.v6 { "p.key" } else { "i.project" };
        let sql = format!(
            "SELECT {} FROM {} WHERE {condition} \
             ORDER BY i.sort_order, {order_project}, i.number LIMIT ?",
            self.issue_columns(),
            self.issue_source()
        );
        params.push(Value::from(limit as i64 + 1));
        let rows = match self.rows(&sql, &params) {
            Err(error) if filter.source.is_some() && error.is_missing_table("sources") => {
                Vec::new()
            }
            rows => rows?,
        };
        let mut items = self.issues_from(rows)?;
        let next_cursor = if items.len() > limit {
            items.truncate(limit);
            items.last().map(IssueRecord::cursor)
        } else {
            None
        };
        Ok(Page { items, next_cursor })
    }

    fn column_condition(&self, filter: &ColumnFilter) -> String {
        let labels = self.table("labels");
        let values = "(SELECT value FROM json_each(?))";
        let column = match filter.column {
            IssueColumn::Labels => {
                let issue_col = if self.v6 { "l.issue_id" } else { "l.issue" };
                let exists = format!(
                    "EXISTS (SELECT 1 FROM {labels} l WHERE {issue_col} = i.id AND l.label IN {values})"
                );
                return if filter.none_of {
                    format!("NOT {exists}")
                } else {
                    exists
                };
            }
            IssueColumn::Id => "i.id",
            IssueColumn::Project => {
                if self.v6 {
                    "i.project_id"
                } else {
                    "i.project"
                }
            }
            IssueColumn::Title => "i.title",
            IssueColumn::Status => "i.status",
            IssueColumn::Category => "s.category",
            IssueColumn::Priority => "i.priority",
            IssueColumn::Parent => {
                if self.v6 {
                    "i.parent_id"
                } else {
                    "i.parent"
                }
            }
            IssueColumn::Order => "i.sort_order",
            IssueColumn::Revision => "i.revision",
            IssueColumn::UpdatedAt => "i.updated_at",
        };
        if filter.none_of {
            format!("({column} IS NULL OR {column} NOT IN {values})")
        } else {
            format!("{column} IN {values}")
        }
    }

    fn column_filter_values(&self, filter: &ColumnFilter) -> Result<String, StoreError> {
        if !self.v6
            || !matches!(
                filter.column,
                IssueColumn::Id | IssueColumn::Project | IssueColumn::Parent
            )
        {
            return Ok(serde_json::Value::Array(filter.values.clone()).to_string());
        }
        let mut resolved = Vec::with_capacity(filter.values.len());
        for value in &filter.values {
            let id = match value.as_str() {
                Some(text) if filter.column == IssueColumn::Project => {
                    self.resolve_project_id(text)?.unwrap_or(-1)
                }
                Some(text) => self.resolve_issue_id(text)?.unwrap_or(-1),
                None => -1,
            };
            resolved.push(serde_json::Value::from(id));
        }
        Ok(serde_json::Value::Array(resolved).to_string())
    }

    fn issues_from(&self, rows: Vec<Row>) -> Result<Vec<IssueRecord>, StoreError> {
        let mut issues: Vec<IssueRecord> = rows.iter().map(issue_from_row).collect();
        if issues.is_empty() {
            return Ok(issues);
        }
        let (col, ids) = if self.v6 {
            let array: Vec<serde_json::Value> = issues
                .iter()
                .map(|issue| serde_json::Value::from(issue.row_id))
                .collect();
            ("issue_id", serde_json::Value::Array(array).to_string())
        } else {
            let array: Vec<String> = issues.iter().map(|issue| issue.id.clone()).collect();
            ("issue", json_array(&array))
        };
        let sql = format!(
            "SELECT {col}, label FROM {} WHERE {col} IN (SELECT value FROM json_each(?)) \
             ORDER BY {col}, label",
            self.table("labels")
        );
        for row in self.rows(&sql, &[ids.into()])? {
            let cells = Cells(&row);
            let label = cells.text(1);
            let found = if self.v6 {
                let issue_id = cells.int(0);
                issues.iter_mut().find(|issue| issue.row_id == issue_id)
            } else {
                let issue_id = cells.text(0);
                issues.iter_mut().find(|issue| issue.id == issue_id)
            };
            if let Some(issue) = found {
                issue.labels.push(label);
            }
        }
        Ok(issues)
    }

    pub fn relations(&self, id: &str) -> Result<Vec<RelationRecord>, StoreError> {
        let relations = self.table("relations");
        let issues = self.table("issues");
        let statuses = self.table("statuses");
        let (param, sql) = if self.v6 {
            let Some(issue_id) = self.resolve_issue_id(id)? else {
                return Ok(Vec::new());
            };
            let projects = self.table("projects");
            let side = |own: &str, other: &str, direction: &str| {
                format!(
                    "SELECT r.kind, '{direction}', p.key || '-' || o.number, o.title, o.status, s.category \
                     FROM {relations} r JOIN {issues} o ON o.id = r.{other} \
                     JOIN {projects} p ON p.id = o.project_id \
                     LEFT JOIN {statuses} s ON s.project_id = o.project_id AND s.key = o.status \
                     WHERE r.{own} = ?"
                )
            };
            let sql = format!(
                "{} UNION ALL {} ORDER BY 2 DESC, 1, 3",
                side("source_id", "target_id", "outgoing"),
                side("target_id", "source_id", "incoming")
            );
            (Value::from(issue_id), sql)
        } else {
            let side = |own: &str, other: &str, direction: &str| {
                format!(
                    "SELECT r.kind, '{direction}', o.id, o.title, o.status, s.category \
                     FROM {relations} r JOIN {issues} o ON o.id = r.{other} \
                     LEFT JOIN {statuses} s ON s.project = o.project AND s.key = o.status \
                     WHERE r.{own} = ?"
                )
            };
            let sql = format!(
                "{} UNION ALL {} ORDER BY 2 DESC, 1, 3",
                side("source", "target", "outgoing"),
                side("target", "source", "incoming")
            );
            (Value::from(id), sql)
        };
        Ok(self
            .rows(&sql, &[param.clone(), param])?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                RelationRecord {
                    kind: cells.text(0),
                    direction: if cells.text(1) == "outgoing" {
                        Direction::Outgoing
                    } else {
                        Direction::Incoming
                    },
                    issue: cells.text(2),
                    title: cells.text(3),
                    status: cells.text(4),
                    category: cells.opt_text(5),
                }
            })
            .collect())
    }

    pub fn children(&self, id: &str) -> Result<Vec<String>, StoreError> {
        let (param, sql) = if self.v6 {
            let Some(issue_id) = self.resolve_issue_id(id)? else {
                return Ok(Vec::new());
            };
            let sql = format!(
                "SELECT p.key || '-' || i.number FROM {} i \
                 JOIN {} p ON p.id = i.project_id \
                 WHERE i.parent_id = ? ORDER BY i.sort_order, p.key, i.number",
                self.table("issues"),
                self.table("projects")
            );
            (Value::from(issue_id), sql)
        } else {
            let sql = format!(
                "SELECT id FROM {} WHERE parent = ? ORDER BY sort_order, project, number",
                self.table("issues")
            );
            (Value::from(id), sql)
        };
        Ok(self
            .rows(&sql, &[param])?
            .iter()
            .map(|row| Cells(row).text(0))
            .collect())
    }

    pub fn notes(&self, id: &str, limit: usize) -> Result<Vec<NoteRecord>, StoreError> {
        let (param, sql) = if self.v6 {
            let Some(issue_id) = self.resolve_issue_id(id)? else {
                return Ok(Vec::new());
            };
            let sql = format!(
                "SELECT text, author, at FROM (SELECT number, text, author, at FROM {} \
                 WHERE issue_id = ? ORDER BY number DESC LIMIT ?) ORDER BY number",
                self.table("notes")
            );
            (Value::from(issue_id), sql)
        } else {
            if let Some(at) = &self.at
                && !self.has_snapshot_table(&at.hash, "notes")?
            {
                return Ok(Vec::new());
            }
            let sql = format!(
                "SELECT text, author, at FROM (SELECT number, text, author, at FROM {} \
                 WHERE issue = ? ORDER BY number DESC LIMIT ?) ORDER BY number",
                self.table("notes")
            );
            (Value::from(id), sql)
        };
        let rows = match self.rows(&sql, &[param, Value::from(limit as i64)]) {
            Err(error) if error.is_missing_table("notes") => return Ok(Vec::new()),
            rows => rows?,
        };
        Ok(rows
            .iter()
            .map(|row| {
                let cells = Cells(row);
                NoteRecord {
                    text: cells.text(0),
                    author: cells.text(1),
                    at: cells.text(2),
                }
            })
            .collect())
    }

    pub fn source(&self, id: &str) -> Result<Option<SourceRecord>, StoreError> {
        if !self.v6 {
            return Ok(self.sources_where("src.issue = ?", &[id.into()])?.pop());
        }
        let Some(issue_id) = self.resolve_issue_id(id)? else {
            return Ok(None);
        };
        Ok(self
            .sources_where("src.issue_id = ?", &[issue_id.into()])?
            .pop())
    }

    pub fn sources(&self, project: &str, name: &str) -> Result<Vec<SourceRecord>, StoreError> {
        if !self.v6 {
            return self.sources_where(
                "src.project = ? AND src.name = ?",
                &[project.into(), name.into()],
            );
        }
        let Some(project_id) = self.resolve_project_id(project)? else {
            return Ok(Vec::new());
        };
        self.sources_where(
            "src.project_id = ? AND src.name = ?",
            &[project_id.into(), name.into()],
        )
    }

    fn sources_where(
        &self,
        condition: &str,
        params: &[Value],
    ) -> Result<Vec<SourceRecord>, StoreError> {
        let sql = if self.v6 {
            format!(
                "SELECT p.key || '-' || i.number, src.name, src.key, s.category, src.finished_evidence \
                 FROM {} src JOIN {} i ON i.id = src.issue_id \
                 JOIN {} p ON p.id = i.project_id \
                 LEFT JOIN {} s ON s.project_id = i.project_id AND s.key = i.status \
                 WHERE {condition} ORDER BY p.key, i.number",
                self.table("sources"),
                self.table("issues"),
                self.table("projects"),
                self.table("statuses")
            )
        } else {
            format!(
                "SELECT src.issue, src.name, src.key, s.category, src.finished_evidence \
                 FROM {} src JOIN {} i ON i.id = src.issue \
                 LEFT JOIN {} s ON s.project = i.project AND s.key = i.status \
                 WHERE {condition} ORDER BY src.issue",
                self.table("sources"),
                self.table("issues"),
                self.table("statuses")
            )
        };
        let rows = match self.rows(&sql, params) {
            Err(error) if error.is_missing_table("sources") => return Ok(Vec::new()),
            rows => rows?,
        };
        Ok(rows
            .iter()
            .map(|row| {
                let cells = Cells(row);
                SourceRecord {
                    issue: cells.text(0),
                    name: cells.text(1),
                    key: cells.text(2),
                    category: cells.opt_text(3),
                    finished_evidence: cells.opt_text(4),
                }
            })
            .collect())
    }

    pub fn imported_links(&self, id: &str) -> Result<Vec<ImportedLink>, StoreError> {
        let (param, sql) = if self.v6 {
            let Some(issue_id) = self.resolve_issue_id(id)? else {
                return Ok(Vec::new());
            };
            let sql = format!(
                "SELECT kind, id FROM {} WHERE issue_id = ? ORDER BY kind, id",
                self.table("imported_links")
            );
            (Value::from(issue_id), sql)
        } else {
            if let Some(at) = &self.at
                && !self.has_snapshot_table(&at.hash, "imported_links")?
            {
                return Ok(Vec::new());
            }
            let sql = format!(
                "SELECT kind, id FROM {} WHERE issue = ? ORDER BY kind, id",
                self.table("imported_links")
            );
            (Value::from(id), sql)
        };
        let rows = match self.rows(&sql, &[param]) {
            Err(error) if error.is_missing_table("imported_links") => return Ok(Vec::new()),
            rows => rows?,
        };
        Ok(rows
            .iter()
            .map(|row| {
                let cells = Cells(row);
                ImportedLink {
                    kind: cells.text(0),
                    id: cells.text(1),
                }
            })
            .collect())
    }

    fn relation_display_sql(
        &self,
        relation_table: &str,
        extra_join: &str,
        where_clause: &str,
    ) -> String {
        let table = self.table(relation_table);
        if self.v6 {
            let issues = self.table("issues");
            let projects = self.table("projects");
            format!(
                "SELECT ps.key || '-' || isrc.number, r.kind, pt.key || '-' || itgt.number \
                 FROM {table} r {extra_join}\
                 JOIN {issues} isrc ON isrc.id = r.source_id \
                 JOIN {projects} ps ON ps.id = isrc.project_id \
                 JOIN {issues} itgt ON itgt.id = r.target_id \
                 JOIN {projects} pt ON pt.id = itgt.project_id \
                 {where_clause}ORDER BY 1, 2, 3"
            )
        } else {
            format!(
                "SELECT r.source, r.kind, r.target FROM {table} r \
                 {extra_join}{where_clause}ORDER BY r.source, r.kind, r.target"
            )
        }
    }

    /// The relations that imports of the source `name` made, as (source issue, kind, target issue).
    pub fn imported_relations(
        &self,
        project: &str,
        name: &str,
    ) -> Result<Vec<(String, String, String)>, StoreError> {
        let sources = self.table("sources");
        let (params, sql) = if self.v6 {
            let Some(project_id) = self.resolve_project_id(project)? else {
                return Ok(Vec::new());
            };
            (
                vec![Value::from(project_id), Value::from(name)],
                self.relation_display_sql(
                    "imported_relations",
                    &format!("JOIN {sources} src ON src.issue_id = r.source_id "),
                    "WHERE src.project_id = ? AND src.name = ? ",
                ),
            )
        } else {
            (
                vec![Value::from(project), Value::from(name)],
                self.relation_display_sql(
                    "imported_relations",
                    &format!("JOIN {sources} src ON src.issue = r.source "),
                    "WHERE src.project = ? AND src.name = ? ",
                ),
            )
        };
        Ok(self
            .rows(&sql, &params)?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                (cells.text(0), cells.text(1), cells.text(2))
            })
            .collect())
    }

    pub fn has_relation_kind(&self, kind: &str) -> Result<bool, StoreError> {
        let sql = format!(
            "SELECT 1 FROM {} WHERE kind = ? LIMIT 1",
            self.table("relations")
        );
        Ok(self.row(&sql, &[kind.into()])?.is_some())
    }

    pub fn graph(&self) -> Result<Graph, StoreError> {
        let select = if self.v7 {
            "SELECT p.key || '-' || i.number, \
             CASE WHEN p_par.key IS NOT NULL THEN p_par.key || '-' || par.number ELSE NULL END, \
             i.status, s.category, p.key, i.claim_branch, i.last_claim_branch"
        } else if self.v6 {
            "SELECT p.key || '-' || i.number, \
             CASE WHEN p_par.key IS NOT NULL THEN p_par.key || '-' || par.number ELSE NULL END, \
             i.status, s.category, p.key, i.claim_branch, NULL"
        } else {
            "SELECT i.id, i.parent, i.status, s.category, i.project, i.claim_branch, NULL"
        };
        let issues_sql = format!("{select} FROM {} ORDER BY i.id", self.issue_source());
        let links_sql = self.relation_display_sql("relations", "", "");
        let issues = self
            .rows(&issues_sql, &[])?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                WaitNode {
                    id: cells.text(0),
                    parent: cells.opt_text(1),
                    status: cells.text(2),
                    category: cells.opt_text(3),
                    project: cells.text(4),
                    claim_branch: cells.opt_text(5),
                    last_claim_branch: cells.opt_text(6),
                }
            })
            .collect();
        let links = self
            .rows(&links_sql, &[])?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                Link {
                    source: cells.text(0),
                    kind: cells.text(1),
                    target: cells.text(2),
                }
            })
            .collect();
        Ok(Graph { issues, links })
    }

    pub fn commit_seq_by_prefix(&self, prefix: &str) -> Result<Option<i64>, StoreError> {
        Ok(commit_row_by_prefix(self.connection, prefix)?.map(|row| Cells(&row).int(0)))
    }
}

fn issue_from_row(row: &Row) -> IssueRecord {
    let cells = Cells(row);
    let claim = cells.opt_text(15).map(|holder| Claim {
        holder,
        branch: cells.text(16),
        worktree: cells.text(17),
        since: cells.text(18),
    });
    IssueRecord {
        id: cells.text(0),
        project: cells.text(1),
        number: cells.int(2),
        title: cells.text(3),
        status: cells.text(4),
        category: cells.opt_text(5),
        priority: cells.int(6),
        labels: Vec::new(),
        assignee: cells.opt_text(7),
        parent: cells.opt_text(8),
        milestone: cells.opt_text(9),
        order: cells.real(10),
        due: cells.opt_text(11),
        description: cells.opt_text(12),
        acceptance: cells.opt_text(13),
        evidence: cells.opt_text(14),
        claim,
        revision: cells.int(19),
        created_by: cells.text(20),
        created_at: cells.text(21),
        updated_at: cells.text(22),
        row_id: cells.int(23),
        project_id: cells.int(24),
    }
}

impl IssueRecord {
    pub fn cursor(&self) -> String {
        format!("i:{}:{}:{}", self.order, self.project, self.number)
    }
}

fn parse_issue_cursor(cursor: &str) -> Result<(f64, String, i64), StoreError> {
    let mut parts = cursor.splitn(4, ':');
    let (Some("i"), Some(order), Some(project), Some(number)) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return Err(StoreError::BadCursor);
    };
    let order: f64 = order.parse().map_err(|_| StoreError::BadCursor)?;
    let number: i64 = number.parse().map_err(|_| StoreError::BadCursor)?;
    if !order.is_finite() || project.is_empty() {
        return Err(StoreError::BadCursor);
    }
    Ok((order, project.to_owned(), number))
}

pub(crate) fn json_array(items: &[String]) -> String {
    serde_json::Value::from(items.to_vec()).to_string()
}

fn last_indexed_when_behind_head(connection: &Connection) -> Result<Option<At>, StoreError> {
    let indexed = query_one(
        connection,
        "SELECT seq, hash FROM commit_index ORDER BY seq DESC LIMIT 1",
        &[],
    )?
    .map(|row| at_from_row(connection, &row));
    match indexed {
        Some(at) if at.hash != super::index::head(connection)? => Ok(Some(at)),
        _ => Ok(None),
    }
}

fn is_valid_commit_prefix(prefix: &str) -> bool {
    (7..=64).contains(&prefix.len())
        && prefix
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn commit_row_by_prefix(connection: &Connection, prefix: &str) -> Result<Option<Row>, StoreError> {
    if !is_valid_commit_prefix(prefix) {
        return Ok(None);
    }
    let rows = query(
        connection,
        "SELECT seq, hash FROM commit_index WHERE substr(hash, 1, ?) = ? LIMIT 2",
        &[Value::from(prefix.len() as i64), prefix.into()],
    )?;
    if rows.len() == 1 {
        Ok(rows.into_iter().next())
    } else {
        Ok(None)
    }
}

fn commit_with_prefix(connection: &Connection, prefix: &str) -> Result<At, StoreError> {
    match commit_row_by_prefix(connection, prefix)? {
        Some(row) => Ok(at_from_row(connection, &row)),
        None => Err(StoreError::UnknownCommit(prefix.to_owned())),
    }
}

fn commit_at_time(connection: &Connection, time: &str) -> Result<At, StoreError> {
    let moment = super::clock::parse(time)?;
    let latest = query_one(
        connection,
        "SELECT seq, hash FROM commit_index WHERE at <= ? ORDER BY seq DESC LIMIT 1",
        &[moment.into()],
    )?;
    let row = match latest {
        Some(row) => row,
        None => query_one(
            connection,
            "SELECT seq, hash FROM commit_index ORDER BY seq LIMIT 1",
            &[],
        )?
        .ok_or_else(|| StoreError::Corrupt("the commit index is empty".into()))?,
    };
    Ok(at_from_row(connection, &row))
}

fn at_from_row(connection: &Connection, row: &Row) -> At {
    let cells = Cells(row);
    let seq = cells.int(0);
    let hash = cells.text(1);
    let v6 = commit_is_v6(connection, &hash);
    let v7 = commit_is_v7(connection, &hash);
    At { seq, hash, v6, v7 }
}

pub(crate) fn parse_issue_key_number(id: &str) -> Option<(&str, i64)> {
    let (key, number) = id.rsplit_once('-')?;
    if number.is_empty()
        || number.starts_with('0')
        || !number.bytes().all(|byte| byte.is_ascii_digit())
    {
        return None;
    }
    let number = number.parse::<i64>().ok()?;
    Some((key, number))
}
