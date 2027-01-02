use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::sync::RwLock;

use super::backend::{Cells, MAX_SQL_PARAMS, SqlBackend, SqlRow, SqlValue, read_head_seq};
use super::bundle::{
    ProjectRow, SlimIssue, parse_labels_json, read_all_projects, read_project_row,
};
use super::commit_id;
use super::error::StoreError;
use super::migrate::Migration;
use super::readiness::{GraphPredicate, ReadinessGraph};
use super::snapshot::{
    BoardSnapshot, HistoricalIssueDetails, has_migration_after, load_snapshot_at,
    replay_issue_descriptions, replay_issue_details,
};
use super::types::{
    AsOf, AssigneeFilter, Claim, ClaimFilter, ColumnFilter, Direction, Graph, HolderSession,
    ImportedLink, IssueColumn, IssueFilter, IssueRecord, KeyOwner, KeyedIssue, Link, NoteRecord,
    Page, Project, RelationRecord, SourceRecord, WaitNode,
};
use crate::domain::Principal;

pub struct View<'c> {
    backend: &'c dyn SqlBackend,
    mode: ViewMode<'c>,
}

enum ViewMode<'c> {
    Live {
        head_seq: i64,
        commit_hash: Option<String>,
        in_tx: bool,
        readiness: Option<&'c RwLock<Option<ReadinessGraph>>>,
        current_schema: i64,
        migrations: &'c [Migration],
    },
    Historical {
        seq: i64,
        hash: Option<String>,
        snapshot: Box<BoardSnapshot>,
        details_cache: RefCell<BTreeMap<i64, HistoricalIssueDetails>>,
        current_schema: i64,
        migrations: &'c [Migration],
    },
}

const LIVE_ISSUE_COLUMNS: &str = "p.key || '-' || i.number, p.key, i.number, i.title, i.status, s.category, i.priority, \
     i.assignee, CASE WHEN p_par.key IS NOT NULL THEN p_par.key || '-' || par.number ELSE NULL END, \
     i.milestone, i.sort_order, i.due, i.description, i.acceptance, i.evidence, i.labels, \
     i.claim_holder, i.claim_branch, i.claim_worktree, i.claim_since, i.revision, i.created_by, \
     i.created_at, i.updated_at, i.id, i.project_id, i.claim_machine";

const LIVE_ISSUE_SOURCE: &str = "issues i JOIN projects p ON p.id = i.project_id \
     LEFT JOIN statuses s ON s.project_id = i.project_id AND s.key = i.status \
     LEFT JOIN issues par ON par.id = i.parent_id \
     LEFT JOIN projects p_par ON p_par.id = par.project_id";

impl<'c> View<'c> {
    pub(crate) fn live_with_cache(
        backend: &'c dyn SqlBackend,
        readiness: Option<&'c RwLock<Option<ReadinessGraph>>>,
        current_schema: i64,
        migrations: &'c [Migration],
        in_tx: bool,
    ) -> Result<View<'c>, StoreError> {
        let head_seq = read_head_seq(backend)?;
        Ok(View {
            backend,
            mode: ViewMode::Live {
                head_seq,
                commit_hash: None,
                in_tx,
                readiness,
                current_schema,
                migrations,
            },
        })
    }

    pub fn resolve(
        backend: &'c dyn SqlBackend,
        readiness: Option<&'c RwLock<Option<ReadinessGraph>>>,
        current_schema: i64,
        migrations: &'c [Migration],
        as_of: &AsOf,
    ) -> Result<View<'c>, StoreError> {
        let head_seq = read_head_seq(backend)?;
        let (target_seq, hash) = match as_of {
            AsOf::Now => {
                return Ok(View {
                    backend,
                    mode: ViewMode::Live {
                        head_seq,
                        commit_hash: None,
                        in_tx: false,
                        readiness,
                        current_schema,
                        migrations,
                    },
                });
            }
            AsOf::Commit(prefix) => {
                let Some((seq, hash)) = commit_id::resolve_prefix(backend, prefix)? else {
                    return Err(StoreError::UnknownCommit(prefix.to_owned()));
                };
                (seq, Some(hash))
            }
            AsOf::Time(time) => {
                let moment = super::clock::parse(time)?;
                match find_seq_at_time(backend, head_seq, &moment)? {
                    Some((seq, hash)) => (seq, Some(hash)),
                    None => {
                        return Ok(View {
                            backend,
                            mode: ViewMode::Historical {
                                seq: 0,
                                hash: None,
                                snapshot: Box::new(BoardSnapshot::empty(current_schema)),
                                details_cache: RefCell::new(BTreeMap::new()),
                                current_schema,
                                migrations,
                            },
                        });
                    }
                }
            }
        };

        if target_seq == head_seq {
            return Ok(View {
                backend,
                mode: ViewMode::Live {
                    head_seq,
                    commit_hash: hash,
                    in_tx: false,
                    readiness,
                    current_schema,
                    migrations,
                },
            });
        }

        let snapshot = load_snapshot_at(backend, target_seq, head_seq, current_schema, migrations)?;
        Ok(View {
            backend,
            mode: ViewMode::Historical {
                seq: target_seq,
                hash,
                snapshot: Box::new(snapshot),
                details_cache: RefCell::new(BTreeMap::new()),
                current_schema,
                migrations,
            },
        })
    }

    pub fn backend(&self) -> &'c dyn SqlBackend {
        self.backend
    }

    pub fn current_schema(&self) -> i64 {
        match &self.mode {
            ViewMode::Live { current_schema, .. } | ViewMode::Historical { current_schema, .. } => {
                *current_schema
            }
        }
    }

    pub fn migrations(&self) -> &'c [Migration] {
        match &self.mode {
            ViewMode::Live { migrations, .. } | ViewMode::Historical { migrations, .. } => {
                migrations
            }
        }
    }

    pub(crate) fn historical_snapshot(&self) -> Option<&BoardSnapshot> {
        match &self.mode {
            ViewMode::Live { .. } => None,
            ViewMode::Historical { snapshot, .. } => Some(snapshot),
        }
    }

    pub fn commit(&self) -> Option<&str> {
        match &self.mode {
            ViewMode::Live { commit_hash, .. } => commit_hash.as_deref(),
            ViewMode::Historical { hash, .. } => hash.as_deref(),
        }
    }

    pub(crate) fn bound(&self) -> Option<i64> {
        match &self.mode {
            ViewMode::Live {
                head_seq,
                commit_hash,
                ..
            } => commit_hash.as_ref().map(|_| *head_seq),
            ViewMode::Historical { seq, .. } => Some(*seq),
        }
    }

    pub(crate) fn rows(&self, sql: &str, params: &[SqlValue]) -> Result<Vec<SqlRow>, StoreError> {
        self.backend.query(sql, params)
    }

    pub(crate) fn row(&self, sql: &str, params: &[SqlValue]) -> Result<Option<SqlRow>, StoreError> {
        self.backend.query_one(sql, params)
    }

    pub(crate) fn decode_patch(
        &self,
        event_schema: i64,
        raw: &str,
    ) -> Result<super::bundle::Patch, StoreError> {
        super::snapshot::decode_event_patch(
            raw,
            event_schema,
            self.current_schema(),
            self.migrations(),
        )
    }

    pub(crate) fn issue_details(
        &self,
        issue_id: i64,
    ) -> Result<Option<HistoricalIssueDetails>, StoreError> {
        let ViewMode::Historical {
            seq,
            details_cache,
            current_schema,
            migrations,
            ..
        } = &self.mode
        else {
            return Ok(None);
        };
        if let Some(cached) = details_cache.borrow().get(&issue_id) {
            return Ok(Some(cached.clone()));
        }
        let replayed =
            replay_issue_details(self.backend, issue_id, *seq, *current_schema, migrations)?;
        details_cache
            .borrow_mut()
            .insert(issue_id, replayed.clone());
        Ok(Some(replayed))
    }

    pub(crate) fn resolve_project_id(&self, key: &str) -> Result<Option<i64>, StoreError> {
        if let Some(snapshot) = self.historical_snapshot()
            && let Some(id) = snapshot_project_id(snapshot, key)
        {
            return Ok(Some(id));
        }
        self.resolve_live_project_id(key)
    }

    pub(crate) fn resolve_live_project_id(&self, key: &str) -> Result<Option<i64>, StoreError> {
        resolve_live_project_id(self.backend, key)
    }

    pub(crate) fn resolve_issue_id(&self, id: &str) -> Result<Option<i64>, StoreError> {
        let Some((key, number)) = parse_issue_key_number(id) else {
            return Ok(None);
        };
        let Some(project_id) = self.resolve_project_id(key)? else {
            return Ok(None);
        };
        if let Some(snapshot) = self.historical_snapshot() {
            return Ok(snapshot_issue_id(snapshot, project_id, number));
        }
        self.live_issue_id_for_project(project_id, number)
    }

    pub(crate) fn resolve_live_issue_id(&self, id: &str) -> Result<Option<i64>, StoreError> {
        let Some((key, number)) = parse_issue_key_number(id) else {
            return Ok(None);
        };
        let Some(project_id) = self.resolve_live_project_id(key)? else {
            return Ok(None);
        };
        self.live_issue_id_for_project(project_id, number)
    }

    pub(crate) fn resolve_snapshot_or_live_issue_id(
        &self,
        id: &str,
    ) -> Result<Option<i64>, StoreError> {
        if let Some(id) = self.resolve_issue_id(id)? {
            return Ok(Some(id));
        }
        self.resolve_live_issue_id(id)
    }

    fn live_issue_id_for_project(
        &self,
        project_id: i64,
        number: i64,
    ) -> Result<Option<i64>, StoreError> {
        Ok(self
            .row(
                "SELECT id FROM issues WHERE project_id = ? AND number = ?",
                &[project_id.into(), number.into()],
            )?
            .map(|row| Cells(&row).int(0)))
    }

    pub fn key_owner(&self, key: &str) -> Result<Option<KeyOwner>, StoreError> {
        if let Some(snapshot) = self.historical_snapshot() {
            if let Some(project) = snapshot.projects.values().find(|p| p.key == key) {
                return Ok(Some(KeyOwner {
                    project_id: project.id,
                    current_key: project.key.clone(),
                    is_current: true,
                }));
            }
            if let Some(project) = snapshot
                .projects
                .values()
                .find(|p| p.old_keys.iter().any(|old| old == key))
            {
                return Ok(Some(KeyOwner {
                    project_id: project.id,
                    current_key: project.key.clone(),
                    is_current: false,
                }));
            }
            return Ok(None);
        }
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
        if let Some(snapshot) = self.historical_snapshot()
            && let Some(project) = snapshot.projects.get(&project_id)
        {
            return Ok(Some(project.key.clone()));
        }
        self.live_project_key(project_id)
    }

    pub(crate) fn live_project_key(&self, project_id: i64) -> Result<Option<String>, StoreError> {
        Ok(self
            .row(
                "SELECT key FROM projects WHERE id = ?",
                &[project_id.into()],
            )?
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
        let Some(project_id) = self.resolve_project_id(key)? else {
            return Ok(None);
        };
        self.project_by_id(project_id)
    }

    pub(crate) fn project_by_id(&self, project_id: i64) -> Result<Option<Project>, StoreError> {
        if let Some(snapshot) = self.historical_snapshot() {
            return Ok(snapshot
                .projects
                .get(&project_id)
                .map(ProjectRow::to_project));
        }
        Ok(read_project_row(self.backend, project_id)?.map(|row| row.to_project()))
    }

    pub fn project_by_repository(&self, repository: &str) -> Result<Option<Project>, StoreError> {
        self.project_by_column("repository", repository, |project| {
            project.repository.as_deref() == Some(repository)
        })
    }

    pub fn project_by_remote(&self, remote: &str) -> Result<Option<Project>, StoreError> {
        self.project_by_column("remote", remote, |project| {
            project.remote.as_deref() == Some(remote)
        })
    }

    fn project_by_column(
        &self,
        column: &str,
        value: &str,
        matches: impl Fn(&ProjectRow) -> bool,
    ) -> Result<Option<Project>, StoreError> {
        if let Some(snapshot) = self.historical_snapshot() {
            return Ok(snapshot
                .projects
                .values()
                .find(|project| matches(project))
                .map(ProjectRow::to_project));
        }
        let Some(row) = self.row(
            &format!("SELECT id FROM projects WHERE {column} = ?"),
            &[value.into()],
        )?
        else {
            return Ok(None);
        };
        self.project_by_id(Cells(&row).int(0))
    }

    pub fn projects(&self) -> Result<Vec<Project>, StoreError> {
        let mut projects: Vec<Project> = if let Some(snapshot) = self.historical_snapshot() {
            snapshot
                .projects
                .values()
                .map(ProjectRow::to_project)
                .collect()
        } else {
            read_all_projects(self.backend)?
                .values()
                .map(ProjectRow::to_project)
                .collect()
        };
        projects.sort_by(|a, b| a.key.cmp(&b.key));
        Ok(projects)
    }

    pub fn issue(&self, id: &str) -> Result<Option<IssueRecord>, StoreError> {
        let Some(issue_id) = self.resolve_issue_id(id)? else {
            return Ok(None);
        };
        if let Some(snapshot) = self.historical_snapshot() {
            let Some(slim) = snapshot.issues.get(&issue_id) else {
                return Ok(None);
            };
            let details = self.issue_details(issue_id)?.unwrap_or_default();
            return Ok(slim.to_issue_record(
                &snapshot.projects,
                &snapshot.issues,
                details.description,
                details.acceptance,
                details.evidence,
            ));
        }
        let sql = format!("SELECT {LIVE_ISSUE_COLUMNS} FROM {LIVE_ISSUE_SOURCE} WHERE i.id = ?");
        Ok(self
            .rows(&sql, &[issue_id.into()])?
            .iter()
            .map(issue_from_row)
            .collect::<Result<Vec<_>, _>>()?
            .pop())
    }

    pub fn keyed_issue(&self, key: &str) -> Result<Option<KeyedIssue>, StoreError> {
        if let Some(snapshot) = self.historical_snapshot() {
            for slim in snapshot.issues.values() {
                if slim.client_key.as_deref() == Some(key) {
                    let Some(proj) = snapshot.projects.get(&slim.project_id) else {
                        continue;
                    };
                    return Ok(Some(KeyedIssue {
                        id: format!("{}-{}", proj.key, slim.number),
                        request: slim.client_request.clone(),
                    }));
                }
            }
            return Ok(None);
        }
        Ok(self
            .row(
                "SELECT p.key || '-' || i.number, i.client_request \
                 FROM issues i JOIN projects p ON p.id = i.project_id WHERE i.client_key = ?",
                &[key.into()],
            )?
            .map(|row| {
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
        if matches!(self.mode, ViewMode::Historical { .. }) {
            return self.issues_historical(filter, cursor, limit);
        }

        let resolved_project_id = match &filter.project {
            Some(project) => Some(self.resolve_project_id(project)?.unwrap_or(-1)),
            None => None,
        };
        let exact_assignee = match &filter.assignee {
            Some(AssigneeFilter::Exact(assignee)) => {
                Some(super::json::canonical("assignee", assignee)?)
            }
            Some(AssigneeFilter::AnyHuman) | None => None,
        };
        let cursor_tuple = cursor.map(parse_issue_cursor).transpose()?;

        let mut all_in_graph = filter.milestone.is_none()
            && filter.source.is_none()
            && filter
                .text
                .as_deref()
                .is_none_or(|text| text.split_whitespace().next().is_none());
        let mut predicates: Vec<GraphPredicate> = Vec::new();
        if let Some(pid) = resolved_project_id {
            predicates.push(GraphPredicate::Project(pid));
        }

        let mut column_sql: Vec<(String, SqlValue)> = Vec::with_capacity(filter.columns.len());
        for column_filter in &filter.columns {
            let cond = column_condition(column_filter);
            let sql_json = match column_filter.column {
                IssueColumn::Id | IssueColumn::Project | IssueColumn::Parent => {
                    let ints = self
                        .resolve_column_entity_ids(column_filter.column, &column_filter.values)?;
                    let json = serde_json::Value::Array(
                        ints.iter().copied().map(serde_json::Value::from).collect(),
                    )
                    .to_string();
                    predicates.push(GraphPredicate::Column {
                        column: column_filter.column,
                        none_of: column_filter.none_of,
                        ints,
                        strs: Vec::new(),
                    });
                    json
                }
                IssueColumn::Status | IssueColumn::Category => {
                    if column_filter.values.iter().all(|v| v.is_string()) {
                        let strs = column_filter
                            .values
                            .iter()
                            .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                            .collect();
                        predicates.push(GraphPredicate::Column {
                            column: column_filter.column,
                            none_of: column_filter.none_of,
                            ints: Vec::new(),
                            strs,
                        });
                    } else {
                        all_in_graph = false;
                    }
                    serde_json::Value::Array(column_filter.values.clone()).to_string()
                }
                _ => {
                    all_in_graph = false;
                    serde_json::Value::Array(column_filter.values.clone()).to_string()
                }
            };
            column_sql.push((cond, sql_json.into()));
        }

        match &filter.assignee {
            Some(AssigneeFilter::AnyHuman) => predicates.push(GraphPredicate::AssigneeAnyHuman),
            Some(AssigneeFilter::Exact(_)) => all_in_graph = false,
            None => {}
        }
        match &filter.claim {
            Some(ClaimFilter::Any) => predicates.push(GraphPredicate::ClaimAny),
            Some(ClaimFilter::Unclaimed) => predicates.push(GraphPredicate::ClaimUnclaimed),
            Some(ClaimFilter::Mine { .. }) => all_in_graph = false,
            None => {}
        }

        if let ViewMode::Live {
            head_seq,
            in_tx: false,
            readiness: Some(lock),
            ..
        } = &self.mode
            && let Ok(guard) = lock.read()
            && let Some(graph) = guard.as_ref()
            && graph.seq() == *head_seq
            && (all_in_graph || !predicates.is_empty())
        {
            let cursor_ref = cursor_tuple
                .as_ref()
                .map(|(order, proj, num)| (*order, proj.as_str(), *num));
            let ids = graph.matching_issue_ids(&predicates, cursor_ref);
            drop(guard);
            if ids.is_empty() {
                return Ok(Page {
                    items: Vec::new(),
                    next_cursor: None,
                });
            }
            if all_in_graph {
                return self.fetch_live_issues_by_ids(&ids, limit);
            }
        }

        let mut conditions: Vec<String> = Vec::new();
        let mut params: Vec<SqlValue> = Vec::new();
        if let Some(pid) = resolved_project_id {
            conditions.push("i.project_id = ?".into());
            params.push(pid.into());
        }
        for (cond, param) in column_sql {
            conditions.push(cond);
            params.push(param);
        }
        match &filter.assignee {
            Some(AssigneeFilter::AnyHuman) => {
                conditions.push("json_extract(i.assignee, '$.kind') = 'human'".into());
            }
            Some(AssigneeFilter::Exact(_)) => {
                if let Some(canonical_assignee) = exact_assignee {
                    conditions.push("i.assignee = ?".into());
                    params.push(canonical_assignee.into());
                }
            }
            None => {}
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
                Some(HolderSession {
                    principal,
                    harness,
                    session,
                }) => {
                    params.push(key.as_str().into());
                    params.push(session.as_str().into());
                    params.push(harness.as_str().into());
                    let principal_cond = match principal {
                        None => "json_extract(i.claim_holder, '$.principal') IS NULL",
                        Some(p) => {
                            params.push(p.kind().into());
                            params.push(p.id().into());
                            "json_extract(i.claim_holder, '$.principal.kind') = ? \
                             AND json_extract(i.claim_holder, '$.principal.id') = ?"
                        }
                    };
                    conditions.push(format!(
                        "(i.claim_key = ? OR (json_extract(i.claim_holder, '$.session') = ? \
                         AND json_extract(i.claim_holder, '$.harness') = ? \
                         AND json_extract(i.claim_holder, '$.kind') = 'agent' \
                         AND {principal_cond}))"
                    ));
                }
            },
            Some(ClaimFilter::Any) => conditions.push("i.claim_holder IS NOT NULL".into()),
            Some(ClaimFilter::Unclaimed) => conditions.push("i.claim_holder IS NULL".into()),
            None => {}
        }
        if let Some(source) = &filter.source {
            conditions.push(
                "EXISTS (SELECT 1 FROM sources src WHERE src.issue_id = i.id AND src.name = ?)"
                    .into(),
            );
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
        if let Some((order, project, number)) = cursor_tuple {
            conditions.push(
                "(i.sort_order > ? OR (i.sort_order = ? AND (p.key > ? \
                 OR (p.key = ? AND i.number > ?))))"
                    .into(),
            );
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
        let sql = format!(
            "SELECT {LIVE_ISSUE_COLUMNS} FROM {LIVE_ISSUE_SOURCE} WHERE {condition} \
             ORDER BY i.sort_order, p.key, i.number LIMIT ?"
        );
        params.push(SqlValue::from(limit as i64 + 1));
        let items = self
            .rows(&sql, &params)?
            .iter()
            .map(issue_from_row)
            .collect::<Result<Vec<_>, _>>()?;
        Ok(finish_issue_page(items, limit))
    }

    fn fetch_live_issues_by_ids(
        &self,
        ids: &[i64],
        limit: usize,
    ) -> Result<Page<IssueRecord>, StoreError> {
        let wanted = &ids[..limit.saturating_add(1).min(ids.len())];
        let mut by_id: BTreeMap<i64, IssueRecord> = BTreeMap::new();
        for chunk in wanted.chunks(MAX_SQL_PARAMS.max(1)) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT {LIVE_ISSUE_COLUMNS} FROM {LIVE_ISSUE_SOURCE} WHERE i.id IN ({placeholders})"
            );
            let params: Vec<SqlValue> = chunk.iter().map(|&id| SqlValue::from(id)).collect();
            for row in self.rows(&sql, &params)? {
                let record = issue_from_row(&row)?;
                by_id.insert(record.row_id, record);
            }
        }
        let items: Vec<IssueRecord> = wanted.iter().filter_map(|id| by_id.remove(id)).collect();
        Ok(finish_issue_page(items, limit))
    }

    fn issues_historical(
        &self,
        filter: &IssueFilter,
        cursor: Option<&str>,
        limit: usize,
    ) -> Result<Page<IssueRecord>, StoreError> {
        let ViewMode::Historical {
            seq,
            snapshot,
            current_schema,
            migrations,
            ..
        } = &self.mode
        else {
            unreachable!("issues_historical called on live view");
        };
        let (seq, current_schema) = (*seq, *current_schema);
        let project_filter_id = match &filter.project {
            Some(key) => match self.resolve_project_id(key)? {
                Some(id) => Some(id),
                None => {
                    return Ok(Page {
                        items: Vec::new(),
                        next_cursor: None,
                    });
                }
            },
            None => None,
        };
        let exact_assignee = match &filter.assignee {
            Some(AssigneeFilter::Exact(assignee)) => {
                Some(super::json::canonical("assignee", assignee)?)
            }
            Some(AssigneeFilter::AnyHuman) | None => None,
        };
        let cursor_tuple = cursor.map(parse_issue_cursor).transpose()?;
        let resolved_columns = self.resolve_column_filters(&filter.columns)?;

        let mut candidates: Vec<(&SlimIssue, &str)> = Vec::new();
        for slim in snapshot.issues.values() {
            let Some(proj) = snapshot.projects.get(&slim.project_id) else {
                continue;
            };
            if let Some(pid) = project_filter_id
                && slim.project_id != pid
            {
                continue;
            }
            if !resolved_columns.iter().all(|col| col.matches(slim, proj)) {
                continue;
            }
            match &filter.assignee {
                Some(AssigneeFilter::AnyHuman) => {
                    let is_human = slim
                        .assignee
                        .as_deref()
                        .and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
                        .is_some_and(|v| v.get("kind").and_then(|k| k.as_str()) == Some("human"));
                    if !is_human {
                        continue;
                    }
                }
                Some(AssigneeFilter::Exact(_)) if slim.assignee != exact_assignee => {
                    continue;
                }
                Some(AssigneeFilter::Exact(_)) => {}
                None => {}
            }
            if let Some(expected) = &filter.milestone
                && slim.milestone.as_deref() != Some(expected.as_str())
            {
                continue;
            }
            if let Some(claim_filter) = &filter.claim
                && !matches_claim_filter(slim, claim_filter)
            {
                continue;
            }
            if let Some(source_name) = &filter.source
                && !snapshot
                    .sources
                    .get(&slim.id)
                    .is_some_and(|s| s.name == *source_name)
            {
                continue;
            }
            if let Some((c_order, ref c_proj, c_num)) = cursor_tuple {
                let cmp = (
                    slim.sort_order.total_cmp(&c_order),
                    proj.key.as_str().cmp(c_proj.as_str()),
                    slim.number.cmp(&c_num),
                );
                let after = cmp.0.is_gt()
                    || (cmp.0.is_eq() && (cmp.1.is_gt() || (cmp.1.is_eq() && cmp.2.is_gt())));
                if !after {
                    continue;
                }
            }
            candidates.push((slim, proj.key.as_str()));
        }

        candidates.sort_by(|(a, a_proj), (b, b_proj)| {
            a.sort_order
                .total_cmp(&b.sort_order)
                .then_with(|| a_proj.cmp(b_proj))
                .then_with(|| a.number.cmp(&b.number))
        });

        let words: Vec<String> = filter
            .text
            .iter()
            .flat_map(|t| t.split_whitespace())
            .map(str::to_lowercase)
            .collect();

        let mut items: Vec<IssueRecord> = Vec::with_capacity(limit + 1);
        if words.is_empty() {
            for (slim, _) in candidates.into_iter().take(limit + 1) {
                if let Some(record) =
                    slim.to_issue_record(&snapshot.projects, &snapshot.issues, None, None, None)
                {
                    items.push(record);
                }
            }
        } else {
            let mut need_desc: Vec<(i64, i64)> = Vec::new();
            for &(slim, _) in &candidates {
                let title_lower = slim.title.to_lowercase();
                if !words.iter().all(|w| title_lower.contains(w)) {
                    need_desc.push((slim.id, slim.revision));
                }
            }
            let descriptions = if need_desc.is_empty() {
                BTreeMap::new()
            } else {
                load_historical_descriptions(
                    self.backend,
                    &need_desc,
                    seq,
                    current_schema,
                    migrations,
                )?
            };
            for (slim, _) in candidates {
                let title_lower = slim.title.to_lowercase();
                let desc = descriptions.get(&slim.id).cloned().unwrap_or(None);
                let desc_lower = desc.as_deref().unwrap_or("").to_lowercase();
                if words
                    .iter()
                    .all(|w| title_lower.contains(w) || desc_lower.contains(w))
                    && let Some(record) =
                        slim.to_issue_record(&snapshot.projects, &snapshot.issues, desc, None, None)
                {
                    items.push(record);
                    if items.len() > limit {
                        break;
                    }
                }
            }
        }

        Ok(finish_issue_page(items, limit))
    }

    fn resolve_column_entity_ids(
        &self,
        column: IssueColumn,
        values: &[serde_json::Value],
    ) -> Result<Vec<i64>, StoreError> {
        let mut ids = Vec::with_capacity(values.len());
        for value in values {
            let id = match value.as_str() {
                Some(text) if column == IssueColumn::Project => {
                    self.resolve_project_id(text)?.unwrap_or(-1)
                }
                Some(text) => self.resolve_issue_id(text)?.unwrap_or(-1),
                None => -1,
            };
            ids.push(id);
        }
        Ok(ids)
    }

    fn resolve_column_filters(
        &self,
        filters: &[ColumnFilter],
    ) -> Result<Vec<ResolvedColumnFilter>, StoreError> {
        let mut out = Vec::with_capacity(filters.len());
        for filter in filters {
            let resolved = match filter.column {
                IssueColumn::Id | IssueColumn::Parent | IssueColumn::Project => ColumnValues::Ints(
                    self.resolve_column_entity_ids(filter.column, &filter.values)?,
                ),
                IssueColumn::Priority | IssueColumn::Revision => {
                    ColumnValues::Ints(filter.values.iter().filter_map(|v| v.as_i64()).collect())
                }
                IssueColumn::Order => {
                    ColumnValues::Reals(filter.values.iter().filter_map(|v| v.as_f64()).collect())
                }
                IssueColumn::Labels
                | IssueColumn::Title
                | IssueColumn::Status
                | IssueColumn::Category
                | IssueColumn::UpdatedAt => ColumnValues::Strings(
                    filter
                        .values
                        .iter()
                        .filter_map(|v| v.as_str().map(ToOwned::to_owned))
                        .collect(),
                ),
            };
            out.push(ResolvedColumnFilter {
                column: filter.column,
                none_of: filter.none_of,
                values: resolved,
            });
        }
        Ok(out)
    }

    pub fn relations(&self, id: &str) -> Result<Vec<RelationRecord>, StoreError> {
        let Some(issue_id) = self.resolve_issue_id(id)? else {
            return Ok(Vec::new());
        };
        if let Some(snapshot) = self.historical_snapshot() {
            let mut records = Vec::new();
            for rel in &snapshot.relations {
                let (direction, other_id) = if rel.source_id == issue_id {
                    (Direction::Outgoing, rel.target_id)
                } else if rel.target_id == issue_id {
                    (Direction::Incoming, rel.source_id)
                } else {
                    continue;
                };
                let Some(other) = snapshot.issues.get(&other_id) else {
                    continue;
                };
                let Some(other_proj) = snapshot.projects.get(&other.project_id) else {
                    continue;
                };
                let category = other_proj
                    .status_category(&other.status)
                    .map(ToOwned::to_owned);
                records.push(RelationRecord {
                    kind: rel.kind.clone(),
                    direction,
                    issue: format!("{}-{}", other_proj.key, other.number),
                    title: other.title.clone(),
                    status: other.status.clone(),
                    category,
                });
            }
            records.sort_by(|a, b| {
                let a_dir = match a.direction {
                    Direction::Outgoing => "outgoing",
                    Direction::Incoming => "incoming",
                };
                let b_dir = match b.direction {
                    Direction::Outgoing => "outgoing",
                    Direction::Incoming => "incoming",
                };
                b_dir
                    .cmp(a_dir)
                    .then_with(|| a.kind.cmp(&b.kind))
                    .then_with(|| a.issue.cmp(&b.issue))
            });
            return Ok(records);
        }

        let side = |own: &str, other: &str, direction: &str| {
            format!(
                "SELECT r.kind, '{direction}', p.key || '-' || o.number, o.title, o.status, s.category \
                 FROM relations r JOIN issues o ON o.id = r.{other} \
                 JOIN projects p ON p.id = o.project_id \
                 LEFT JOIN statuses s ON s.project_id = o.project_id AND s.key = o.status \
                 WHERE r.{own} = ?"
            )
        };
        let sql = format!(
            "{} UNION ALL {} ORDER BY 2 DESC, 1, 3",
            side("source_id", "target_id", "outgoing"),
            side("target_id", "source_id", "incoming")
        );
        let param = SqlValue::from(issue_id);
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
        let Some(issue_id) = self.resolve_issue_id(id)? else {
            return Ok(Vec::new());
        };
        if let Some(snapshot) = self.historical_snapshot() {
            let mut kids: Vec<(f64, &str, i64, String)> = snapshot
                .issues
                .values()
                .filter(|slim| slim.parent_id == Some(issue_id))
                .filter_map(|slim| {
                    let proj = snapshot.projects.get(&slim.project_id)?;
                    Some((
                        slim.sort_order,
                        proj.key.as_str(),
                        slim.number,
                        format!("{}-{}", proj.key, slim.number),
                    ))
                })
                .collect();
            kids.sort_by(|a, b| {
                a.0.total_cmp(&b.0)
                    .then_with(|| a.1.cmp(b.1))
                    .then_with(|| a.2.cmp(&b.2))
            });
            return Ok(kids.into_iter().map(|(_, _, _, id)| id).collect());
        }
        Ok(self
            .rows(
                "SELECT p.key || '-' || i.number FROM issues i \
                 JOIN projects p ON p.id = i.project_id \
                 WHERE i.parent_id = ? ORDER BY i.sort_order, p.key, i.number",
                &[issue_id.into()],
            )?
            .iter()
            .map(|row| Cells(row).text(0))
            .collect())
    }

    pub fn notes(&self, id: &str, limit: usize) -> Result<Vec<NoteRecord>, StoreError> {
        let Some(issue_id) = self.resolve_issue_id(id)? else {
            return Ok(Vec::new());
        };
        if let Some(details) = self.issue_details(issue_id)? {
            let start = details.notes.len().saturating_sub(limit);
            return Ok(details.notes[start..]
                .iter()
                .map(|n| NoteRecord {
                    text: n.text.clone(),
                    author: n.author.clone(),
                    at: n.at.clone(),
                })
                .collect());
        }
        Ok(self
            .rows(
                "SELECT text, author, at FROM (SELECT number, text, author, at FROM notes \
                 WHERE issue_id = ? ORDER BY number DESC LIMIT ?) ORDER BY number",
                &[issue_id.into(), SqlValue::from(limit as i64)],
            )?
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
        let Some(issue_id) = self.resolve_issue_id(id)? else {
            return Ok(None);
        };
        if let Some(snapshot) = self.historical_snapshot() {
            let Some(src) = snapshot.sources.get(&issue_id) else {
                return Ok(None);
            };
            return Ok(historical_source_record(snapshot, src));
        }
        Ok(self
            .sources_where("src.issue_id = ?", &[issue_id.into()])?
            .pop())
    }

    pub fn sources(&self, project: &str, name: &str) -> Result<Vec<SourceRecord>, StoreError> {
        let Some(project_id) = self.resolve_project_id(project)? else {
            return Ok(Vec::new());
        };
        if let Some(snapshot) = self.historical_snapshot() {
            let mut items: Vec<(&str, i64, SourceRecord)> = snapshot
                .sources
                .values()
                .filter(|src| src.project_id == project_id && src.name == name)
                .filter_map(|src| {
                    let slim = snapshot.issues.get(&src.issue_id)?;
                    let proj = snapshot.projects.get(&slim.project_id)?;
                    let rec = historical_source_record(snapshot, src)?;
                    Some((proj.key.as_str(), slim.number, rec))
                })
                .collect();
            items.sort_by(|a, b| a.0.cmp(b.0).then_with(|| a.1.cmp(&b.1)));
            return Ok(items.into_iter().map(|(_, _, r)| r).collect());
        }
        self.sources_where(
            "src.project_id = ? AND src.name = ?",
            &[project_id.into(), name.into()],
        )
    }

    fn sources_where(
        &self,
        condition: &str,
        params: &[SqlValue],
    ) -> Result<Vec<SourceRecord>, StoreError> {
        let sql = format!(
            "SELECT p.key || '-' || i.number, src.name, src.key, s.category, src.finished_evidence \
             FROM sources src JOIN issues i ON i.id = src.issue_id \
             JOIN projects p ON p.id = i.project_id \
             LEFT JOIN statuses s ON s.project_id = i.project_id AND s.key = i.status \
             WHERE {condition} ORDER BY p.key, i.number"
        );
        Ok(self
            .rows(&sql, params)?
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
        let Some(issue_id) = self.resolve_issue_id(id)? else {
            return Ok(Vec::new());
        };
        if let Some(details) = self.issue_details(issue_id)? {
            return Ok(details
                .imported_links
                .iter()
                .map(|l| ImportedLink {
                    kind: l.kind.clone(),
                    id: l.id.clone(),
                })
                .collect());
        }
        Ok(self
            .rows(
                "SELECT kind, id FROM imported_links WHERE issue_id = ? ORDER BY kind, id",
                &[issue_id.into()],
            )?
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

    pub fn imported_relations(
        &self,
        project: &str,
        name: &str,
    ) -> Result<Vec<(String, String, String)>, StoreError> {
        let Some(project_id) = self.resolve_project_id(project)? else {
            return Ok(Vec::new());
        };
        if let Some(snapshot) = self.historical_snapshot() {
            let mut items = Vec::new();
            for rel in &snapshot.imported_relations {
                let Some(src) = snapshot.sources.get(&rel.source_id) else {
                    continue;
                };
                if src.project_id != project_id || src.name != name {
                    continue;
                }
                let (Some(isrc), Some(itgt)) = (
                    snapshot.issues.get(&rel.source_id),
                    snapshot.issues.get(&rel.target_id),
                ) else {
                    continue;
                };
                let (Some(ps), Some(pt)) = (
                    snapshot.projects.get(&isrc.project_id),
                    snapshot.projects.get(&itgt.project_id),
                ) else {
                    continue;
                };
                items.push((
                    format!("{}-{}", ps.key, isrc.number),
                    rel.kind.clone(),
                    format!("{}-{}", pt.key, itgt.number),
                ));
            }
            items.sort();
            return Ok(items);
        }
        Ok(self
            .rows(
                "SELECT ps.key || '-' || isrc.number, r.kind, pt.key || '-' || itgt.number \
                 FROM imported_relations r \
                 JOIN sources src ON src.issue_id = r.source_id \
                 JOIN issues isrc ON isrc.id = r.source_id \
                 JOIN projects ps ON ps.id = isrc.project_id \
                 JOIN issues itgt ON itgt.id = r.target_id \
                 JOIN projects pt ON pt.id = itgt.project_id \
                 WHERE src.project_id = ? AND src.name = ? \
                 ORDER BY 1, 2, 3",
                &[project_id.into(), name.into()],
            )?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                (cells.text(0), cells.text(1), cells.text(2))
            })
            .collect())
    }

    pub fn has_relation_kind(&self, kind: &str) -> Result<bool, StoreError> {
        match &self.mode {
            ViewMode::Historical { snapshot, .. } => {
                return Ok(snapshot.relations.iter().any(|r| r.kind == kind));
            }
            ViewMode::Live {
                head_seq,
                in_tx: false,
                readiness: Some(lock),
                ..
            } => {
                if let Ok(guard) = lock.read()
                    && let Some(graph) = guard.as_ref()
                    && graph.seq() == *head_seq
                {
                    return Ok(graph.has_relation_kind(kind));
                }
            }
            ViewMode::Live { .. } => {}
        }
        Ok(self
            .row(
                "SELECT 1 FROM relations WHERE kind = ? LIMIT 1",
                &[kind.into()],
            )?
            .is_some())
    }

    pub fn graph(&self) -> Result<Graph, StoreError> {
        match &self.mode {
            ViewMode::Historical { snapshot, .. } => {
                return Ok(ReadinessGraph::from_snapshot(snapshot).to_graph());
            }
            ViewMode::Live {
                head_seq,
                in_tx: false,
                readiness: Some(lock),
                ..
            } => {
                if let Ok(guard) = lock.read()
                    && let Some(graph) = guard.as_ref()
                    && graph.seq() == *head_seq
                {
                    return Ok(graph.to_graph());
                }
            }
            ViewMode::Live { .. } => {}
        }

        let issues = self
            .rows(
                &format!(
                    "SELECT p.key || '-' || i.number, \
                     CASE WHEN p_par.key IS NOT NULL THEN p_par.key || '-' || par.number ELSE NULL END, \
                     i.status, s.category, p.key, i.claim_branch, i.last_claim_branch \
                     FROM {LIVE_ISSUE_SOURCE} ORDER BY i.id"
                ),
                &[],
            )?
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
            .rows(
                "SELECT ps.key || '-' || isrc.number, r.kind, pt.key || '-' || itgt.number \
                 FROM relations r \
                 JOIN issues isrc ON isrc.id = r.source_id \
                 JOIN projects ps ON ps.id = isrc.project_id \
                 JOIN issues itgt ON itgt.id = r.target_id \
                 JOIN projects pt ON pt.id = itgt.project_id \
                 ORDER BY 1, 2, 3",
                &[],
            )?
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

    pub fn last_claim(&self, issue: &str) -> Result<Option<(String, i64)>, StoreError> {
        let Some(issue_id) = self.resolve_issue_id(issue)? else {
            return Ok(None);
        };
        if let Some(snapshot) = self.historical_snapshot() {
            return Ok(snapshot
                .issues
                .get(&issue_id)
                .and_then(|slim| slim.last_claim_branch.clone().zip(slim.last_claim_seq)));
        }
        Ok(self
            .row(
                "SELECT last_claim_branch, last_claim_seq FROM issues WHERE id = ?",
                &[issue_id.into()],
            )?
            .and_then(|row| {
                let cells = Cells(&row);
                cells.opt_text(0).zip(cells.opt_int(1))
            }))
    }

    pub fn last_landing(&self, issue: &str) -> Result<Option<i64>, StoreError> {
        let Some(issue_id) = self.resolve_issue_id(issue)? else {
            return Ok(None);
        };
        if let Some(snapshot) = self.historical_snapshot() {
            return Ok(snapshot
                .issues
                .get(&issue_id)
                .and_then(|slim| slim.last_landing_seq));
        }
        Ok(self
            .row(
                "SELECT last_landing_seq FROM issues WHERE id = ?",
                &[issue_id.into()],
            )?
            .and_then(|row| Cells(&row).opt_int(0)))
    }

    pub fn bound_since(&self, project: &str) -> Result<Option<i64>, StoreError> {
        let Some(project_id) = self.resolve_project_id(project)? else {
            return Ok(None);
        };
        if let Some(snapshot) = self.historical_snapshot() {
            return Ok(snapshot
                .projects
                .get(&project_id)
                .and_then(|project| project.bound_since));
        }
        Ok(self
            .row(
                "SELECT bound_since FROM projects WHERE id = ?",
                &[project_id.into()],
            )?
            .and_then(|row| Cells(&row).opt_int(0)))
    }

    pub fn commit_seq_by_prefix(&self, prefix: &str) -> Result<Option<i64>, StoreError> {
        Ok(commit_id::resolve_prefix(self.backend, prefix)?.map(|(seq, _)| seq))
    }
}

fn finish_issue_page(mut items: Vec<IssueRecord>, limit: usize) -> Page<IssueRecord> {
    let next_cursor = if items.len() > limit {
        items.truncate(limit);
        items.last().map(IssueRecord::cursor)
    } else {
        None
    };
    Page { items, next_cursor }
}

fn find_seq_at_time(
    backend: &dyn SqlBackend,
    head_seq: i64,
    moment: &str,
) -> Result<Option<(i64, String)>, StoreError> {
    if head_seq == 0 {
        return Ok(None);
    }
    let Some(min_row) = backend.query_one(
        "SELECT seq, commit_id, at FROM events ORDER BY seq ASC LIMIT 1",
        &[],
    )?
    else {
        return Ok(None);
    };
    let mcells = Cells(&min_row);
    let min_seq = mcells.int(0);
    let min_hash = mcells.text(1);
    let min_at = mcells.text(2);
    if moment < min_at.as_str() {
        return Ok(None);
    }
    let mut best_seq = min_seq;
    let mut best_hash = min_hash;
    let mut lo = min_seq + 1;
    let mut hi = head_seq;
    while lo <= hi {
        let mid = lo + (hi - lo) / 2;
        if let Some(row) = backend.query_one(
            "SELECT commit_id, at FROM events WHERE seq = ?",
            &[mid.into()],
        )? {
            let cells = Cells(&row);
            let hash = cells.text(0);
            let at = cells.text(1);
            if at.as_str() <= moment {
                best_seq = mid;
                best_hash = hash;
                lo = mid + 1;
            } else {
                hi = mid - 1;
            }
        } else if let Some(row) = backend.query_one(
            "SELECT seq, commit_id, at FROM events WHERE seq <= ? ORDER BY seq DESC LIMIT 1",
            &[mid.into()],
        )? {
            let cells = Cells(&row);
            let found_seq = cells.int(0);
            let hash = cells.text(1);
            let at = cells.text(2);
            if at.as_str() <= moment {
                best_seq = found_seq;
                best_hash = hash;
                lo = mid + 1;
            } else {
                hi = found_seq - 1;
            }
        } else {
            break;
        }
    }
    Ok(Some((best_seq, best_hash)))
}

fn snapshot_project_id(snapshot: &BoardSnapshot, key: &str) -> Option<i64> {
    snapshot
        .projects
        .values()
        .find(|p| p.key == key)
        .or_else(|| {
            snapshot
                .projects
                .values()
                .find(|p| p.old_keys.iter().any(|old| old == key))
        })
        .map(|p| p.id)
}

fn snapshot_issue_id(snapshot: &BoardSnapshot, project_id: i64, number: i64) -> Option<i64> {
    snapshot
        .issues
        .values()
        .find(|i| i.project_id == project_id && i.number == number)
        .map(|i| i.id)
}

fn historical_source_record(
    snapshot: &BoardSnapshot,
    src: &super::bundle::SourceRow,
) -> Option<SourceRecord> {
    let slim = snapshot.issues.get(&src.issue_id)?;
    let proj = snapshot.projects.get(&slim.project_id)?;
    let category = proj.status_category(&slim.status).map(ToOwned::to_owned);
    Some(SourceRecord {
        issue: format!("{}-{}", proj.key, slim.number),
        name: src.name.clone(),
        key: src.key.clone(),
        category,
        finished_evidence: src.finished_evidence.clone(),
    })
}

fn load_historical_descriptions(
    backend: &dyn SqlBackend,
    candidates: &[(i64, i64)],
    target_seq: i64,
    current_schema: i64,
    migrations: &[Migration],
) -> Result<BTreeMap<i64, Option<String>>, StoreError> {
    let mut descriptions: BTreeMap<i64, Option<String>> = BTreeMap::new();
    let mut replay_needed: BTreeSet<i64> = BTreeSet::new();
    let migrated_after = has_migration_after(backend, target_seq)?;

    if migrated_after {
        replay_needed.extend(candidates.iter().map(|(id, _)| *id));
    } else {
        let rev_map: BTreeMap<i64, i64> = candidates.iter().copied().collect();
        let all_ids: Vec<i64> = rev_map.keys().copied().collect();
        for chunk in all_ids.chunks(MAX_SQL_PARAMS.max(1)) {
            let placeholders = vec!["?"; chunk.len()].join(", ");
            let sql = format!(
                "SELECT id, revision, description FROM issues WHERE id IN ({placeholders})"
            );
            let params: Vec<SqlValue> = chunk.iter().map(|&id| SqlValue::from(id)).collect();
            let mut seen_live = BTreeSet::new();
            for row in backend.query(&sql, &params)? {
                let cells = Cells(&row);
                let id = cells.int(0);
                let live_rev = cells.int(1);
                seen_live.insert(id);
                if rev_map.get(&id) == Some(&live_rev) {
                    descriptions.insert(id, cells.opt_text(2));
                } else {
                    replay_needed.insert(id);
                }
            }
            for &id in chunk {
                if !seen_live.contains(&id) {
                    replay_needed.insert(id);
                }
            }
        }
    }

    if !replay_needed.is_empty() {
        let ids: Vec<i64> = replay_needed.into_iter().collect();
        let replayed =
            replay_issue_descriptions(backend, &ids, target_seq, current_schema, migrations)?;
        descriptions.extend(replayed);
    }
    Ok(descriptions)
}

fn column_condition(filter: &ColumnFilter) -> String {
    let values = "(SELECT value FROM json_each(?))";
    let column = match filter.column {
        IssueColumn::Labels => {
            let exists =
                format!("EXISTS (SELECT 1 FROM json_each(i.labels) l WHERE l.value IN {values})");
            return if filter.none_of {
                format!("NOT {exists}")
            } else {
                exists
            };
        }
        IssueColumn::Id => "i.id",
        IssueColumn::Project => "i.project_id",
        IssueColumn::Title => "i.title",
        IssueColumn::Status => "i.status",
        IssueColumn::Category => "s.category",
        IssueColumn::Priority => "i.priority",
        IssueColumn::Parent => "i.parent_id",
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

enum ColumnValues {
    Ints(Vec<i64>),
    Reals(Vec<f64>),
    Strings(Vec<String>),
}

struct ResolvedColumnFilter {
    column: IssueColumn,
    none_of: bool,
    values: ColumnValues,
}

impl ResolvedColumnFilter {
    fn matches(&self, slim: &SlimIssue, project: &ProjectRow) -> bool {
        let matched = match (self.column, &self.values) {
            (IssueColumn::Labels, ColumnValues::Strings(vals)) => {
                slim.labels.iter().any(|l| vals.iter().any(|v| v == l))
            }
            (IssueColumn::Id, ColumnValues::Ints(vals)) => vals.contains(&slim.id),
            (IssueColumn::Project, ColumnValues::Ints(vals)) => vals.contains(&slim.project_id),
            (IssueColumn::Parent, ColumnValues::Ints(vals)) => match slim.parent_id {
                Some(pid) => vals.contains(&pid),
                None => return self.none_of,
            },
            (IssueColumn::Priority, ColumnValues::Ints(vals)) => vals.contains(&slim.priority),
            (IssueColumn::Revision, ColumnValues::Ints(vals)) => vals.contains(&slim.revision),
            (IssueColumn::Order, ColumnValues::Reals(vals)) => vals.contains(&slim.sort_order),
            (IssueColumn::Title, ColumnValues::Strings(vals)) => {
                vals.iter().any(|v| v == &slim.title)
            }
            (IssueColumn::Status, ColumnValues::Strings(vals)) => {
                vals.iter().any(|v| v == &slim.status)
            }
            (IssueColumn::Category, ColumnValues::Strings(vals)) => {
                match project.status_category(&slim.status) {
                    Some(cat) => vals.iter().any(|v| v == cat),
                    None => return self.none_of,
                }
            }
            (IssueColumn::UpdatedAt, ColumnValues::Strings(vals)) => {
                vals.iter().any(|v| v == &slim.updated_at)
            }
            _ => false,
        };
        if self.none_of { !matched } else { matched }
    }
}

fn matches_claim_filter(slim: &SlimIssue, filter: &ClaimFilter) -> bool {
    match filter {
        ClaimFilter::Mine { key, session: None } => {
            slim.claim.as_ref().is_some_and(|c| c.key == *key)
        }
        ClaimFilter::Mine {
            key,
            session:
                Some(HolderSession {
                    principal,
                    harness,
                    session,
                }),
        } => slim.claim.as_ref().is_some_and(|c| {
            if c.key == *key {
                return true;
            }
            let Ok(holder) = serde_json::from_str::<serde_json::Value>(&c.holder) else {
                return false;
            };
            let principal_matches = match holder.get("principal") {
                None | Some(serde_json::Value::Null) => principal.is_none(),
                Some(raw) => {
                    serde_json::from_value::<Principal>(raw.clone())
                        .ok()
                        .as_ref()
                        == principal.as_ref()
                }
            };
            principal_matches
                && holder.get("kind").and_then(|v| v.as_str()) == Some("agent")
                && holder.get("session").and_then(|v| v.as_str()) == Some(session.as_str())
                && holder.get("harness").and_then(|v| v.as_str()) == Some(harness.as_str())
        }),
        ClaimFilter::Any => slim.claim.is_some(),
        ClaimFilter::Unclaimed => slim.claim.is_none(),
    }
}

fn issue_from_row(row: &SqlRow) -> Result<IssueRecord, StoreError> {
    let cells = Cells(row);
    let claim = cells.opt_text(16).map(|holder| Claim {
        holder,
        branch: cells.text(17),
        worktree: cells.text(18),
        machine: cells.opt_text(26),
        since: cells.text(19),
    });
    Ok(IssueRecord {
        id: cells.text(0),
        project: cells.text(1),
        number: cells.int(2),
        title: cells.text(3),
        status: cells.text(4),
        category: cells.opt_text(5),
        priority: cells.int(6),
        labels: parse_labels_json(&cells.text(15))?,
        assignee: cells.opt_text(7),
        parent: cells.opt_text(8),
        milestone: cells.opt_text(9),
        order: cells.real(10),
        due: cells.opt_text(11),
        description: cells.opt_text(12),
        acceptance: cells.opt_text(13),
        evidence: cells.opt_text(14),
        claim,
        revision: cells.int(20),
        created_by: cells.text(21),
        created_at: cells.text(22),
        updated_at: cells.text(23),
        row_id: cells.int(24),
        project_id: cells.int(25),
    })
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

pub(crate) fn resolve_live_project_id(
    backend: &dyn SqlBackend,
    key: &str,
) -> Result<Option<i64>, StoreError> {
    if let Some(row) = backend.query_one("SELECT id FROM projects WHERE key = ?", &[key.into()])? {
        return Ok(Some(Cells(&row).int(0)));
    }
    Ok(backend
        .query_one(
            "SELECT project_id FROM project_old_keys WHERE key = ?",
            &[key.into()],
        )?
        .map(|row| Cells(&row).int(0)))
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
