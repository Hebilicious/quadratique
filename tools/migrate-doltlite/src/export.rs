use std::collections::{BTreeMap, BTreeSet};
use std::fs::File;
use std::io::{BufWriter, Read, Write};
use std::path::{Path, PathBuf};

use doltlite::{Connection, OpenFlags, Row, Value};

use crate::bundle::{
    BUNDLE_FORMAT, BUNDLE_VERSION, Bundle, BundleEvent, BundleMeta, ClaimRow, FullState,
    GitLandingRow, ImportedLinkRow, IssueRow, NoteRow, ProjectRow, RelationRow, SavedViewRow,
    SavedViewsState, SourceRow, TARGET_SCHEMA_VERSION, WorkflowStatus, diff_states,
};

const CTLD_MAGIC: &[u8; 4] = b"CTLD";
const SQLITE_ERROR: i32 = 1;

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("{path} is not a DoltLite store: {reason}")]
    NotDoltlite { path: PathBuf, reason: String },
    #[error("DoltLite error: {0}")]
    Dolt(#[from] doltlite::Error),
    #[error("corrupt commit {hash}: {reason}")]
    CorruptCommit { hash: String, reason: String },
    #[error("input and output refer to the same file: {0}")]
    SamePath(PathBuf),
    #[error("invalid bundle: {0}")]
    InvalidBundle(String),
    #[error("export verification failed: {0}")]
    VerificationFailed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportReport {
    pub source_schema_version: i64,
    pub event_count: usize,
    pub project_count: usize,
    pub issue_count: usize,
    pub head_commit_id: Option<String>,
}

pub fn export_path(input: &Path, output: &Path) -> Result<ExportReport, ExportError> {
    if same_existing_file(input, output)? {
        return Err(ExportError::SamePath(input.to_path_buf()));
    }
    let bundle = export_store(input)?;
    let file = File::create(output)?;
    let writer = BufWriter::new(file);
    bundle
        .write_jsonl(writer)
        .map_err(ExportError::InvalidBundle)?;
    Ok(report_of(&bundle))
}

pub fn export_to_writer<W: Write>(input: &Path, writer: W) -> Result<ExportReport, ExportError> {
    let bundle = export_store(input)?;
    bundle
        .write_jsonl(writer)
        .map_err(ExportError::InvalidBundle)?;
    Ok(report_of(&bundle))
}

fn report_of(bundle: &Bundle) -> ExportReport {
    ExportReport {
        source_schema_version: bundle.meta.source_schema_version,
        event_count: bundle.events.len(),
        project_count: bundle.state.projects.len(),
        issue_count: bundle.state.issues.len(),
        head_commit_id: bundle.meta.head_commit_id.clone(),
    }
}

fn same_existing_file(input: &Path, output: &Path) -> Result<bool, ExportError> {
    let Ok(in_canon) = input.canonicalize() else {
        return Ok(false);
    };
    if let Ok(out_canon) = output.canonicalize() {
        return Ok(in_canon == out_canon);
    }
    if let (Some(out_parent), Some(out_name)) = (output.parent(), output.file_name()) {
        let parent_dir = if out_parent.as_os_str().is_empty() {
            Path::new(".")
        } else {
            out_parent
        };
        if let Ok(parent_canon) = parent_dir.canonicalize() {
            return Ok(parent_canon.join(out_name) == in_canon);
        }
    }
    Ok(false)
}

pub fn export_store(path: &Path) -> Result<Bundle, ExportError> {
    check_ctld_header(path)?;
    let conn = Connection::open_with_flags(path, OpenFlags::READ_ONLY)?;
    check_dolt_functions(path, &conn)?;
    let source_schema_version = schema_version(&conn)?;
    let head_hash = dolt_head(&conn)?;
    let commits = read_commits(&conn)?;

    let head_shape = SchemaShape::detect(&conn)?;
    let mut id_map = IdMap::seed(&conn, head_shape, &commits)?;
    let mut prev_state = FullState::default();
    let mut events = Vec::with_capacity(commits.len());
    let earliest_mig = commits
        .iter()
        .filter_map(|c| migration_version(&c.message.operation, c.message.reason.as_deref()))
        .min();
    let first_is_mig = commits
        .first()
        .and_then(|c| migration_version(&c.message.operation, c.message.reason.as_deref()))
        .is_some();
    let mut current_shape = match earliest_mig {
        Some(_) if first_is_mig => SchemaShape::default(),
        Some(version) => SchemaShape::for_version((version - 1).max(1)),
        None => head_shape,
    };

    for (index, commit) in commits.iter().enumerate() {
        let seq = (index + 1) as i64;
        let migration_ver =
            migration_version(&commit.message.operation, commit.message.reason.as_deref());
        let is_migration = index == 0 || commit.message.operation == "store.migrate";
        let mut next_state = if is_migration {
            current_shape = current_shape.advance_migration(migration_ver);
            if matches!(migration_ver, Some(v) if v >= head_shape.version())
                && migration_ver.is_some()
            {
                current_shape = current_shape.merge(head_shape);
            }
            read_state_preserving_hot(
                &conn,
                Some(&commit.hash),
                current_shape,
                &prev_state,
                &mut id_map,
            )?
        } else {
            let parent = &commits[index - 1].hash;
            let mut candidate = prev_state.clone();
            match apply_dolt_diff(
                &conn,
                parent,
                &commit.hash,
                current_shape,
                &mut id_map,
                &mut candidate,
            ) {
                Ok(()) => candidate,
                Err(ExportError::Dolt(error)) if error.code == SQLITE_ERROR => {
                    read_state_preserving_hot(
                        &conn,
                        Some(&commit.hash),
                        current_shape,
                        &prev_state,
                        &mut id_map,
                    )?
                }
                Err(error) => return Err(error),
            }
        };

        next_state.seq = seq;
        next_state.schema_version = TARGET_SCHEMA_VERSION;
        if !current_shape.has_v7 {
            update_hot_columns(seq, &prev_state, &mut next_state);
        }

        let patch = diff_states(&prev_state, &next_state);
        events.push(BundleEvent {
            seq,
            commit_id: commit.hash.clone(),
            schema_version: TARGET_SCHEMA_VERSION,
            at: commit.message.at.clone(),
            author: commit.message.actor.clone(),
            operation: commit.message.operation.clone(),
            reason: commit.message.reason.clone(),
            branch: commit.message.branch.clone(),
            worktree: commit.message.worktree.clone(),
            patch,
        });
        prev_state = next_state;
    }

    let head_shape = current_shape.merge(head_shape);
    let mut head_state =
        read_state_preserving_hot(&conn, None, head_shape, &prev_state, &mut id_map)?;
    head_state.seq = prev_state.seq;
    head_state.schema_version = TARGET_SCHEMA_VERSION;

    if let Some(last) = events.last()
        && last.commit_id != head_hash
    {
        return Err(ExportError::VerificationFailed(format!(
            "HEAD hash {head_hash} differs from last exported commit {}",
            last.commit_id
        )));
    }
    if prev_state != head_state {
        return Err(ExportError::VerificationFailed(describe_state_mismatch(
            &prev_state,
            &head_state,
        )));
    }
    verify_replay(&prev_state, &events)?;

    let meta = BundleMeta {
        format: BUNDLE_FORMAT.to_owned(),
        version: BUNDLE_VERSION,
        schema_version: TARGET_SCHEMA_VERSION,
        source_engine: "doltlite".to_owned(),
        source_schema_version,
        event_count: events.len(),
        head_commit_id: events.last().map(|event| event.commit_id.clone()),
    };
    Ok(Bundle {
        meta,
        state: prev_state,
        events,
    })
}

fn read_state_preserving_hot(
    conn: &Connection,
    at: Option<&str>,
    shape: SchemaShape,
    prev_state: &FullState,
    id_map: &mut IdMap,
) -> Result<FullState, ExportError> {
    let mut state = read_state(conn, at, shape, id_map)?;
    if !shape.has_v7 {
        carry_hot_columns(prev_state, &mut state);
    }
    Ok(state)
}

fn verify_replay(expected: &FullState, events: &[BundleEvent]) -> Result<(), ExportError> {
    let mut forward = FullState::default();
    for event in events {
        forward
            .apply_forward(&event.patch)
            .map_err(ExportError::VerificationFailed)?;
    }
    if &forward != expected {
        return Err(ExportError::VerificationFailed(format!(
            "forward replay mismatch: {}",
            describe_state_mismatch(&forward, expected)
        )));
    }
    for event in events.iter().rev() {
        forward
            .apply_backward(&event.patch)
            .map_err(ExportError::VerificationFailed)?;
    }
    if forward != FullState::default() {
        return Err(ExportError::VerificationFailed(
            "backward replay did not return to empty initial state".to_owned(),
        ));
    }
    Ok(())
}

fn describe_state_mismatch(left: &FullState, right: &FullState) -> String {
    if left.seq != right.seq {
        return format!("seq mismatch: {} != {}", left.seq, right.seq);
    }
    let checks = [
        (left.projects != right.projects, "projects"),
        (left.issues != right.issues, "issues"),
        (left.notes != right.notes, "notes"),
        (left.relations != right.relations, "relations"),
        (left.sources != right.sources, "sources"),
        (
            left.imported_links != right.imported_links,
            "imported_links",
        ),
        (
            left.imported_relations != right.imported_relations,
            "imported_relations",
        ),
        (left.git_landings != right.git_landings, "git_landings"),
        (left.held_merges != right.held_merges, "held_merges"),
        (left.saved_views != right.saved_views, "saved_views"),
    ];
    for (differs, name) in checks {
        if differs {
            return format!("{name} mismatch");
        }
    }
    "unknown state mismatch".to_owned()
}

fn check_ctld_header(path: &Path) -> Result<(), ExportError> {
    let mut file = File::open(path)?;
    let mut magic = [0u8; 4];
    if let Err(error) = file.read_exact(&mut magic) {
        return Err(ExportError::NotDoltlite {
            path: path.to_path_buf(),
            reason: error.to_string(),
        });
    }
    if &magic != CTLD_MAGIC {
        return Err(ExportError::NotDoltlite {
            path: path.to_path_buf(),
            reason: "file does not begin with CTLD header".to_owned(),
        });
    }
    Ok(())
}

fn check_dolt_functions(path: &Path, conn: &Connection) -> Result<(), ExportError> {
    conn.query_row("SELECT dolt_version()", &[])
        .map_err(|error| ExportError::NotDoltlite {
            path: path.to_path_buf(),
            reason: error.to_string(),
        })?;
    Ok(())
}

fn dolt_head(conn: &Connection) -> Result<String, ExportError> {
    let row = conn
        .query_row("SELECT dolt_hashof('HEAD')", &[])?
        .ok_or_else(|| {
            ExportError::VerificationFailed("dolt_hashof('HEAD') returned no row".into())
        })?;
    Ok(Cells(&row).text(0))
}

fn schema_version(conn: &Connection) -> Result<i64, ExportError> {
    let row = conn.query_row("PRAGMA user_version", &[])?.ok_or_else(|| {
        ExportError::VerificationFailed("PRAGMA user_version returned no row".into())
    })?;
    Ok(Cells(&row).int(0))
}

struct RawCommit {
    hash: String,
    message: DecodedMessage,
}

struct DecodedMessage {
    operation: String,
    actor: String,
    reason: Option<String>,
    branch: Option<String>,
    worktree: Option<String>,
    at: String,
}

impl DecodedMessage {
    fn decode(text: &str) -> Option<Self> {
        let (_, body) = text.split_once("\n\n")?;
        let body: serde_json::Value = serde_json::from_str(body).ok()?;
        let member = |key: &str| {
            body.get(key)
                .and_then(serde_json::Value::as_str)
                .map(str::to_owned)
        };
        let actor = body
            .get("actor")
            .filter(|actor| actor.is_object())?
            .to_string();
        Some(Self {
            operation: member("operation")?,
            actor,
            reason: member("reason"),
            branch: member("branch"),
            worktree: member("worktree"),
            at: member("at")?,
        })
    }
}

fn read_commits(conn: &Connection) -> Result<Vec<RawCommit>, ExportError> {
    let mut commits = Vec::new();
    for row in conn.query("SELECT commit_hash, message FROM dolt_log", &[])? {
        let cells = Cells(&row);
        let hash = cells.text(0);
        if !is_hex(&hash) {
            return Err(ExportError::CorruptCommit {
                hash,
                reason: "commit hash is not ASCII hex".to_owned(),
            });
        }
        let raw_message = cells.text(1);
        let Some(message) = DecodedMessage::decode(&raw_message) else {
            break;
        };
        commits.push(RawCommit { hash, message });
    }
    commits.reverse();
    Ok(commits)
}

fn is_hex(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_hexdigit())
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SchemaShape {
    has_projects: bool,
    has_saved_views: bool,
    has_imported_issues: bool,
    has_v6: bool,
    has_v7: bool,
}

impl SchemaShape {
    fn detect(conn: &Connection) -> Result<Self, ExportError> {
        let has_projects = probe(conn, "projects", "1")?;
        if !has_projects {
            return Ok(Self::default());
        }
        Ok(Self {
            has_projects: true,
            has_saved_views: probe(conn, "saved_views", "1")?
                || probe(conn, "saved_view_state", "1")?,
            has_imported_issues: probe(conn, "sources", "name")?
                || probe(conn, "imported_links", "1")?
                || probe(conn, "imported_relations", "1")?,
            has_v6: probe(conn, "projects", "id")?,
            has_v7: probe(conn, "projects", "bound_since")?,
        })
    }

    fn for_version(version: i64) -> Self {
        Self {
            has_projects: version >= 1,
            has_saved_views: version >= 2,
            has_imported_issues: version >= 4,
            has_v6: version >= 6,
            has_v7: version >= 7,
        }
    }

    fn version(self) -> i64 {
        if self.has_v7 {
            7
        } else if self.has_v6 {
            6
        } else if self.has_imported_issues {
            4
        } else if self.has_saved_views {
            2
        } else if self.has_projects {
            1
        } else {
            0
        }
    }

    fn merge(self, other: Self) -> Self {
        Self {
            has_projects: self.has_projects || other.has_projects,
            has_saved_views: self.has_saved_views || other.has_saved_views,
            has_imported_issues: self.has_imported_issues || other.has_imported_issues,
            has_v6: self.has_v6 || other.has_v6,
            has_v7: self.has_v7 || other.has_v7,
        }
    }

    fn advance_migration(self, version: Option<i64>) -> Self {
        match version {
            Some(version) => self.merge(Self::for_version(version)),
            None => self,
        }
    }

    fn issue_col(self) -> &'static str {
        if self.has_v6 { "issue_id" } else { "issue" }
    }

    fn project_col(self) -> &'static str {
        if self.has_v6 { "project_id" } else { "project" }
    }

    fn relation_cols(self) -> (&'static str, &'static str) {
        if self.has_v6 {
            ("source_id", "target_id")
        } else {
            ("source", "target")
        }
    }

    fn source_name_col(self) -> &'static str {
        if self.has_v6 || self.has_imported_issues {
            "name"
        } else {
            "tool"
        }
    }

    fn links_table(self) -> &'static str {
        if self.has_imported_issues {
            "imported_links"
        } else {
            "finding_links"
        }
    }

    fn project_select_cols(self, p: &str) -> String {
        let id = if self.has_v6 {
            format!("{p}id")
        } else {
            "NULL".to_owned()
        };
        let bound = if self.has_v7 {
            format!("{p}bound_since")
        } else {
            "NULL".to_owned()
        };
        format!(
            "{id}, {p}key, {p}name, {p}repository, {p}default_branch, {p}moves, {p}extra, {p}next_number, {bound}"
        )
    }

    fn issue_select_cols(self, p: &str) -> String {
        let proj = self.project_col();
        let parent = if self.has_v6 { "parent_id" } else { "parent" };
        let hot = if self.has_v7 {
            format!("{p}last_claim_branch, {p}last_claim_seq, {p}last_landing_seq")
        } else {
            "NULL, NULL, NULL".to_owned()
        };
        format!(
            "{p}id, {p}{proj}, {p}number, {p}title, {p}status, {p}priority, {p}assignee, {p}{parent}, \
             {p}milestone, {p}sort_order, {p}due, {p}description, {p}acceptance, {p}evidence, \
             {p}claim_holder, {p}claim_key, {p}claim_branch, {p}claim_worktree, {p}claim_since, \
             {p}revision, {p}client_key, {p}client_request, {p}created_by, {p}created_at, \
             {p}updated_at, {hot}"
        )
    }
}

fn migration_version(operation: &str, reason: Option<&str>) -> Option<i64> {
    if operation != "store.migrate" {
        return None;
    }
    let rest = reason?.strip_prefix("schema version ")?;
    let digits = rest.split(':').next()?.trim();
    digits.parse().ok()
}

fn is_missing_table(error: &doltlite::Error, table: &str) -> bool {
    error.code == SQLITE_ERROR && error.message.contains(&format!("table not found: {table}"))
}

fn query_or_missing(
    conn: &Connection,
    table: &str,
    sql: &str,
    params: &[Value],
) -> Result<Vec<Row>, ExportError> {
    match conn.query(sql, params) {
        Ok(rows) => Ok(rows),
        Err(error) if is_missing_table(&error, table) => Ok(Vec::new()),
        Err(error) => Err(ExportError::Dolt(error)),
    }
}

fn table_ref(at: Option<&str>, table: &str) -> String {
    match at {
        Some(hash) => format!("dolt_at_{table}('{hash}')"),
        None => table.to_owned(),
    }
}

fn probe(conn: &Connection, table: &str, expr: &str) -> Result<bool, ExportError> {
    let sql = format!("SELECT {expr} FROM {table} LIMIT 0");
    match conn.query_row(&sql, &[]) {
        Ok(_) => Ok(true),
        Err(error) if error.code == SQLITE_ERROR => Ok(false),
        Err(error) => Err(ExportError::Dolt(error)),
    }
}

struct IdMap {
    projects: BTreeMap<String, i64>,
    issues: BTreeMap<String, (i64, i64, i64)>,
    next_project_id: i64,
    next_issue_id: i64,
}

impl IdMap {
    fn seed(
        conn: &Connection,
        head_shape: SchemaShape,
        commits: &[RawCommit],
    ) -> Result<Self, ExportError> {
        let mut map = Self {
            projects: BTreeMap::new(),
            issues: BTreeMap::new(),
            next_project_id: 1,
            next_issue_id: 1,
        };
        if !head_shape.has_projects {
            return Ok(map);
        }
        if head_shape.has_v6 {
            let v6_at = commits
                .iter()
                .find(|commit| {
                    commit.message.operation == "store.migrate"
                        && commit
                            .message
                            .reason
                            .as_deref()
                            .is_some_and(|reason| reason.starts_with("schema version 6:"))
                })
                .map(|commit| commit.hash.as_str());
            if let Some(hash) = v6_at {
                map.load_v6_from(conn, Some(hash))?;
            }
            map.load_v6_from(conn, None)?;
        } else {
            for row in conn.query("SELECT key FROM projects ORDER BY key", &[])? {
                map.alloc_project(&Cells(&row).text(0));
            }
            for row in conn.query(
                "SELECT id, project, number FROM issues ORDER BY project, number",
                &[],
            )? {
                let cells = Cells(&row);
                let text_id = cells.text(0);
                let project_key = cells.text(1);
                let number = cells.int(2);
                map.alloc_issue(&text_id, Some(&project_key), Some(number));
            }
        }
        Ok(map)
    }

    fn load_v6_from(&mut self, conn: &Connection, at: Option<&str>) -> Result<(), ExportError> {
        let projects_table = table_ref(at, "projects");
        let issues_table = table_ref(at, "issues");
        for row in query_or_missing(
            conn,
            "projects",
            &format!("SELECT id, key FROM {projects_table}"),
            &[],
        )? {
            let cells = Cells(&row);
            let id = cells.int(0);
            let key = cells.text(1);
            self.projects.entry(key).or_insert(id);
            self.next_project_id = self.next_project_id.max(id + 1);
        }
        for row in query_or_missing(
            conn,
            "issues",
            &format!(
                "SELECT i.id, p.key || '-' || i.number, i.project_id, i.number \
                 FROM {issues_table} i JOIN {projects_table} p ON p.id = i.project_id"
            ),
            &[],
        )? {
            let cells = Cells(&row);
            let id = cells.int(0);
            let text_id = cells.text(1);
            let project_id = cells.int(2);
            let number = cells.int(3);
            self.issues
                .entry(text_id)
                .or_insert((id, project_id, number));
            self.next_issue_id = self.next_issue_id.max(id + 1);
        }
        Ok(())
    }

    fn alloc_project(&mut self, key: &str) -> i64 {
        if let Some(&id) = self.projects.get(key) {
            return id;
        }
        let id = self.next_project_id;
        self.next_project_id += 1;
        self.projects.insert(key.to_owned(), id);
        id
    }

    fn alloc_issue(
        &mut self,
        text_id: &str,
        project_key: Option<&str>,
        number: Option<i64>,
    ) -> (i64, i64, i64) {
        if let Some(&mapped) = self.issues.get(text_id) {
            return mapped;
        }
        let parsed = text_id
            .rsplit_once('-')
            .and_then(|(k, n)| n.parse::<i64>().ok().map(|num| (k, num)));
        let resolved_key = project_key
            .or_else(|| parsed.map(|(k, _)| k))
            .unwrap_or(text_id);
        let resolved_number = number.or_else(|| parsed.map(|(_, n)| n)).unwrap_or(0);
        let project_id = self.alloc_project(resolved_key);
        let id = self.next_issue_id;
        self.next_issue_id += 1;
        let mapped = (id, project_id, resolved_number);
        self.issues.insert(text_id.to_owned(), mapped);
        mapped
    }
}

fn copy_project_hot_fields(from: &ProjectRow, to: &mut ProjectRow) {
    to.bound_since = from.bound_since;
}

fn copy_issue_hot_fields(from: &IssueRow, to: &mut IssueRow) {
    to.last_claim_branch = from.last_claim_branch.clone();
    to.last_claim_seq = from.last_claim_seq;
    to.last_landing_seq = from.last_landing_seq;
}

fn carry_hot_columns(from: &FullState, to: &mut FullState) {
    for (&project_id, project) in &mut to.projects {
        if let Some(prev) = from.projects.get(&project_id) {
            copy_project_hot_fields(prev, project);
        }
    }
    for (&issue_id, issue) in &mut to.issues {
        if let Some(prev) = from.issues.get(&issue_id) {
            copy_issue_hot_fields(prev, issue);
        }
    }
}

fn update_hot_columns(seq: i64, prev: &FullState, next: &mut FullState) {
    for (&project_id, project) in &mut next.projects {
        let prev_repo = prev
            .projects
            .get(&project_id)
            .and_then(|before| before.repository.as_deref());
        match (&project.repository, prev_repo) {
            (Some(now), Some(before)) if now == before => {}
            (Some(_), _) => project.bound_since = Some(seq),
            (None, _) => project.bound_since = None,
        }
    }
    for (&issue_id, issue) in &mut next.issues {
        if let Some(claim) = &issue.claim {
            let prev_claim = prev
                .issues
                .get(&issue_id)
                .and_then(|before| before.claim.as_ref());
            if prev_claim != Some(claim) {
                issue.last_claim_branch = Some(claim.branch.clone());
                issue.last_claim_seq = Some(seq);
            }
        }
    }
    for landing in next.git_landings.difference(&prev.git_landings) {
        if let Some(issue) = next.issues.get_mut(&landing.issue_id) {
            issue.last_landing_seq = Some(seq);
        }
    }
}

fn read_state(
    conn: &Connection,
    at: Option<&str>,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> Result<FullState, ExportError> {
    let mut state = FullState::default();
    if !shape.has_projects {
        return Ok(state);
    }

    let proj_order = if shape.has_v6 { "id" } else { "key" };
    for row in query_or_missing(
        conn,
        "projects",
        &format!(
            "SELECT {} FROM {} ORDER BY {proj_order}",
            shape.project_select_cols(""),
            table_ref(at, "projects")
        ),
        &[],
    )? {
        let project = project_from_cells(&Cells(&row), 0, shape, id_map);
        state.projects.insert(project.id, project);
    }

    if shape.has_v6 {
        for row in query_or_missing(
            conn,
            "project_old_keys",
            &format!(
                "SELECT project_id, key FROM {} ORDER BY key",
                table_ref(at, "project_old_keys")
            ),
            &[],
        )? {
            let cells = Cells(&row);
            if let Some(project) = state.projects.get_mut(&cells.int(0)) {
                project.old_keys.push(cells.text(1));
            }
        }
    }

    let proj_col = shape.project_col();
    for row in query_or_missing(
        conn,
        "statuses",
        &format!(
            "SELECT {proj_col}, key, name, category FROM {} ORDER BY {proj_col}, position, key",
            table_ref(at, "statuses")
        ),
        &[],
    )? {
        let cells = Cells(&row);
        let pid = resolve_project_cell(&cells, 0, shape, id_map);
        if let Some(project) = state.projects.get_mut(&pid) {
            project.statuses.push(workflow_status_from_cells(&cells, 1));
        }
    }

    for row in query_or_missing(
        conn,
        "issues",
        &format!(
            "SELECT {} FROM {} ORDER BY id",
            shape.issue_select_cols(""),
            table_ref(at, "issues")
        ),
        &[],
    )? {
        let issue = issue_from_cells(&Cells(&row), 0, shape, id_map);
        state.issues.insert(issue.id, issue);
    }

    let issue_col = shape.issue_col();
    for row in query_or_missing(
        conn,
        "labels",
        &format!(
            "SELECT {issue_col}, label FROM {} ORDER BY label",
            table_ref(at, "labels")
        ),
        &[],
    )? {
        let cells = Cells(&row);
        let iid = resolve_issue_cell(&cells, 0, shape, id_map);
        if let Some(issue) = state.issues.get_mut(&iid) {
            issue.labels.push(cells.text(1));
        }
    }

    for row in query_or_missing(
        conn,
        "notes",
        &format!(
            "SELECT {issue_col}, number, text, author, at FROM {}",
            table_ref(at, "notes")
        ),
        &[],
    )? {
        let note = note_from_cells(&Cells(&row), 0, shape, id_map);
        state.notes.insert((note.issue_id, note.number), note);
    }

    let (src_col, tgt_col) = shape.relation_cols();
    for row in query_or_missing(
        conn,
        "relations",
        &format!(
            "SELECT {src_col}, kind, {tgt_col} FROM {}",
            table_ref(at, "relations")
        ),
        &[],
    )? {
        state
            .relations
            .insert(relation_from_cells(&Cells(&row), 0, shape, id_map));
    }

    let name_col = shape.source_name_col();
    for row in query_or_missing(
        conn,
        "sources",
        &format!(
            "SELECT {issue_col}, {proj_col}, {name_col}, key, finished_evidence FROM {}",
            table_ref(at, "sources")
        ),
        &[],
    )? {
        let source = source_from_cells(&Cells(&row), 0, shape, id_map);
        state.sources.insert(source.issue_id, source);
    }

    let links_table = shape.links_table();
    for row in query_or_missing(
        conn,
        links_table,
        &format!(
            "SELECT {issue_col}, kind, id FROM {}",
            table_ref(at, links_table)
        ),
        &[],
    )? {
        state
            .imported_links
            .insert(imported_link_from_cells(&Cells(&row), 0, shape, id_map));
    }

    let (imp_rel_table, imp_rel_sql) = if shape.has_imported_issues {
        (
            "imported_relations",
            format!(
                "SELECT {src_col}, kind, {tgt_col} FROM {}",
                table_ref(at, "imported_relations")
            ),
        )
    } else {
        (
            "finding_blocks",
            format!(
                "SELECT source, 'blocks', target FROM {}",
                table_ref(at, "finding_blocks")
            ),
        )
    };
    for row in query_or_missing(conn, imp_rel_table, &imp_rel_sql, &[])? {
        state
            .imported_relations
            .insert(relation_from_cells(&Cells(&row), 0, shape, id_map));
    }

    for row in query_or_missing(
        conn,
        "git_landings",
        &format!(
            "SELECT {issue_col}, git_commit, {proj_col}, branch, landed_in FROM {}",
            table_ref(at, "git_landings")
        ),
        &[],
    )? {
        state
            .git_landings
            .insert(git_landing_from_cells(&Cells(&row), 0, shape, id_map));
    }

    for row in query_or_missing(
        conn,
        "held_merges",
        &format!("SELECT {issue_col} FROM {}", table_ref(at, "held_merges")),
        &[],
    )? {
        state
            .held_merges
            .insert(resolve_issue_cell(&Cells(&row), 0, shape, id_map));
    }

    if shape.has_saved_views {
        state.saved_views = read_saved_views(conn, at, shape, &state.projects)?;
    }

    Ok(state)
}

fn read_saved_views(
    conn: &Connection,
    at: Option<&str>,
    shape: SchemaShape,
    projects: &BTreeMap<i64, ProjectRow>,
) -> Result<SavedViewsState, ExportError> {
    let (next_id, revision) = query_or_missing(
        conn,
        "saved_view_state",
        &format!(
            "SELECT next_id, revision FROM {}",
            table_ref(at, "saved_view_state")
        ),
        &[],
    )?
    .into_iter()
    .next()
    .map(|row| {
        let cells = Cells(&row);
        (cells.int(0), cells.int(1))
    })
    .unwrap_or((1, 0));

    let sql = if shape.has_v6 {
        format!(
            "SELECT id, name, project_id, project_key, filter, position FROM {} ORDER BY position, id",
            table_ref(at, "saved_views")
        )
    } else {
        format!(
            "SELECT id, name, project, filter, position FROM {} ORDER BY position, id",
            table_ref(at, "saved_views")
        )
    };
    let mut views = Vec::new();
    for row in query_or_missing(conn, "saved_views", &sql, &[])? {
        let cells = Cells(&row);
        if shape.has_v6 {
            views.push(SavedViewRow {
                id: cells.text(0),
                name: cells.text(1),
                project_id: cells.opt_int(2),
                project_key: cells.opt_text(3),
                filter: cells.text(4),
                position: cells.int(5),
            });
        } else {
            let raw_project = cells.opt_text(2);
            let matched_id = raw_project.as_deref().and_then(|key| {
                projects
                    .values()
                    .find(|project| project.key == key)
                    .map(|project| project.id)
            });
            let (project_id, project_key) = match matched_id {
                Some(pid) => (Some(pid), None),
                None => (None, raw_project),
            };
            views.push(SavedViewRow {
                id: cells.text(0),
                name: cells.text(1),
                project_id,
                project_key,
                filter: cells.text(3),
                position: cells.int(4),
            });
        }
    }
    Ok(SavedViewsState {
        next_id,
        revision,
        views,
    })
}

struct DiffCx<'a> {
    conn: &'a Connection,
    refs: &'a [Value; 2],
    shape: SchemaShape,
    id_map: &'a mut IdMap,
}

impl DiffCx<'_> {
    fn query(&self, table: &str, sql: &str) -> Result<Vec<Row>, ExportError> {
        query_or_missing(self.conn, table, sql, self.refs)
    }

    fn apply_sorted_vec_diff<T>(
        &mut self,
        table: &str,
        sql: &str,
        map: &mut BTreeMap<i64, T>,
        resolve_id: fn(&Cells<'_>, usize, SchemaShape, &mut IdMap) -> Option<i64>,
        vec_of: fn(&mut T) -> &mut Vec<String>,
    ) -> Result<(), ExportError> {
        for row in self.query(table, sql)? {
            let cells = Cells(&row);
            let kind = cells.text(0);
            if kind != "added"
                && let (Some(id), Some(item)) = (
                    resolve_id(&cells, 1, self.shape, self.id_map),
                    cells.opt_text(2),
                )
                && let Some(entry) = map.get_mut(&id)
            {
                vec_of(entry).retain(|existing| existing != &item);
            }
            if kind != "removed"
                && let (Some(id), Some(item)) = (
                    resolve_id(&cells, 3, self.shape, self.id_map),
                    cells.opt_text(4),
                )
                && let Some(entry) = map.get_mut(&id)
            {
                push_sorted_unique(vec_of(entry), item);
            }
        }
        Ok(())
    }

    fn apply_map_diffs<K: Ord, V>(
        &mut self,
        table: &str,
        sql: &str,
        target: &mut BTreeMap<K, V>,
        from_key: fn(&Cells<'_>, SchemaShape, &mut IdMap) -> K,
        key_of: fn(&V) -> K,
        parse: fn(&Cells<'_>, SchemaShape, &mut IdMap) -> V,
    ) -> Result<(), ExportError> {
        for row in self.query(table, sql)? {
            let cells = Cells(&row);
            let kind = cells.text(0);
            if kind != "added" {
                target.remove(&from_key(&cells, self.shape, self.id_map));
            }
            if kind != "removed" {
                let value = parse(&cells, self.shape, self.id_map);
                target.insert(key_of(&value), value);
            }
        }
        Ok(())
    }

    fn apply_set_diffs<T: Ord>(
        &mut self,
        table: &str,
        sql: &str,
        to_offset: usize,
        target: &mut BTreeSet<T>,
        parse: fn(&Cells<'_>, usize, SchemaShape, &mut IdMap) -> T,
    ) -> Result<(), ExportError> {
        for row in self.query(table, sql)? {
            let cells = Cells(&row);
            let kind = cells.text(0);
            if kind != "added" {
                target.remove(&parse(&cells, 1, self.shape, self.id_map));
            }
            if kind != "removed" {
                target.insert(parse(&cells, to_offset, self.shape, self.id_map));
            }
        }
        Ok(())
    }
}

fn apply_dolt_diff(
    conn: &Connection,
    parent: &str,
    hash: &str,
    shape: SchemaShape,
    id_map: &mut IdMap,
    state: &mut FullState,
) -> Result<(), ExportError> {
    let refs = [Value::from(parent), Value::from(hash)];
    let mut cx = DiffCx {
        conn,
        refs: &refs,
        shape,
        id_map,
    };
    apply_project_diffs(&mut cx, hash, state)?;
    apply_issue_diffs(&mut cx, state)?;

    let issue_col = shape.issue_col();
    let proj_col = shape.project_col();
    let (src_col, tgt_col) = shape.relation_cols();
    let name_col = shape.source_name_col();
    let links_table = shape.links_table();

    cx.apply_map_diffs(
        "notes",
        &format!(
            "SELECT diff_type, from_{issue_col}, from_number, to_{issue_col}, to_number, \
             to_text, to_author, to_at FROM dolt_diff_notes(?1, ?2)"
        ),
        &mut state.notes,
        |cells, shape, id_map| (resolve_issue_cell(cells, 1, shape, id_map), cells.int(2)),
        |row| (row.issue_id, row.number),
        |cells, shape, id_map| note_from_cells(cells, 3, shape, id_map),
    )?;

    cx.apply_set_diffs(
        "relations",
        &format!(
            "SELECT diff_type, from_{src_col}, from_kind, from_{tgt_col}, \
             to_{src_col}, to_kind, to_{tgt_col} FROM dolt_diff_relations(?1, ?2)"
        ),
        4,
        &mut state.relations,
        relation_from_cells,
    )?;

    cx.apply_map_diffs(
        "sources",
        &format!(
            "SELECT diff_type, from_{issue_col}, to_{issue_col}, to_{proj_col}, to_{name_col}, \
             to_key, to_finished_evidence FROM dolt_diff_sources(?1, ?2)"
        ),
        &mut state.sources,
        |cells, shape, id_map| resolve_issue_cell(cells, 1, shape, id_map),
        |row| row.issue_id,
        |cells, shape, id_map| source_from_cells(cells, 2, shape, id_map),
    )?;

    cx.apply_set_diffs(
        links_table,
        &format!(
            "SELECT diff_type, from_{issue_col}, from_kind, from_id, \
             to_{issue_col}, to_kind, to_id FROM dolt_diff_{links_table}(?1, ?2)"
        ),
        4,
        &mut state.imported_links,
        imported_link_from_cells,
    )?;

    let (imp_rel_table, imp_rel_sql) = if shape.has_imported_issues {
        (
            "imported_relations",
            format!(
                "SELECT diff_type, from_{src_col}, from_kind, from_{tgt_col}, \
                 to_{src_col}, to_kind, to_{tgt_col} FROM dolt_diff_imported_relations(?1, ?2)"
            ),
        )
    } else {
        (
            "finding_blocks",
            "SELECT diff_type, from_source, 'blocks', from_target, \
             to_source, 'blocks', to_target FROM dolt_diff_finding_blocks(?1, ?2)"
                .to_owned(),
        )
    };
    cx.apply_set_diffs(
        imp_rel_table,
        &imp_rel_sql,
        4,
        &mut state.imported_relations,
        relation_from_cells,
    )?;

    cx.apply_set_diffs(
        "git_landings",
        &format!(
            "SELECT diff_type, from_{issue_col}, from_git_commit, from_{proj_col}, from_branch, from_landed_in, \
             to_{issue_col}, to_git_commit, to_{proj_col}, to_branch, to_landed_in \
             FROM dolt_diff_git_landings(?1, ?2)"
        ),
        6,
        &mut state.git_landings,
        git_landing_from_cells,
    )?;

    cx.apply_set_diffs(
        "held_merges",
        &format!(
            "SELECT diff_type, from_{issue_col}, to_{issue_col} FROM dolt_diff_held_merges(?1, ?2)"
        ),
        2,
        &mut state.held_merges,
        resolve_issue_cell,
    )?;

    if shape.has_saved_views && saved_views_changed(conn, &refs)? {
        state.saved_views = read_saved_views(conn, Some(hash), shape, &state.projects)?;
    }
    Ok(())
}

fn apply_project_diffs(
    cx: &mut DiffCx<'_>,
    hash: &str,
    state: &mut FullState,
) -> Result<(), ExportError> {
    let shape = cx.shape;
    let from_col = if shape.has_v6 { "from_id" } else { "from_key" };
    let sql = format!(
        "SELECT diff_type, {from_col}, {} FROM dolt_diff_projects(?1, ?2)",
        shape.project_select_cols("to_")
    );
    for row in cx.query("projects", &sql)? {
        let cells = Cells(&row);
        match cells.text(0).as_str() {
            "removed" => {
                if let Some(pid) = opt_resolve_project_cell(&cells, 1, shape, cx.id_map) {
                    state.projects.remove(&pid);
                }
            }
            "added" | "modified" => {
                let from_pid = opt_resolve_project_cell(&cells, 1, shape, cx.id_map);
                let mut project = project_from_cells(&cells, 2, shape, cx.id_map);
                if let Some(prev) = from_pid.and_then(|id| state.projects.remove(&id)) {
                    if !shape.has_v7 {
                        copy_project_hot_fields(&prev, &mut project);
                    }
                    project.old_keys = prev.old_keys;
                    project.statuses = prev.statuses;
                }
                state.projects.insert(project.id, project);
            }
            _ => {}
        }
    }

    let proj_col = shape.project_col();
    let mut touched_statuses = BTreeSet::new();
    for row in cx.query(
        "statuses",
        &format!("SELECT from_{proj_col}, to_{proj_col} FROM dolt_diff_statuses(?1, ?2)"),
    )? {
        let cells = Cells(&row);
        if let Some(pid) = opt_resolve_project_cell(&cells, 0, shape, cx.id_map) {
            touched_statuses.insert(pid);
        }
        if let Some(pid) = opt_resolve_project_cell(&cells, 1, shape, cx.id_map) {
            touched_statuses.insert(pid);
        }
    }
    for pid in touched_statuses {
        if let Some(project) = state.projects.get_mut(&pid) {
            let param = if shape.has_v6 {
                Value::from(pid)
            } else {
                Value::from(project.key.as_str())
            };
            project.statuses = read_statuses_at(cx.conn, hash, proj_col, &param)?;
        }
    }

    if shape.has_v6 {
        cx.apply_sorted_vec_diff(
            "project_old_keys",
            "SELECT diff_type, from_project_id, from_key, to_project_id, to_key \
             FROM dolt_diff_project_old_keys(?1, ?2)",
            &mut state.projects,
            opt_resolve_project_cell,
            |project| &mut project.old_keys,
        )?;
    }
    Ok(())
}

fn apply_issue_diffs(cx: &mut DiffCx<'_>, state: &mut FullState) -> Result<(), ExportError> {
    let shape = cx.shape;
    let sql = format!(
        "SELECT diff_type, from_id, {} FROM dolt_diff_issues(?1, ?2)",
        shape.issue_select_cols("to_")
    );
    for row in cx.query("issues", &sql)? {
        let cells = Cells(&row);
        match cells.text(0).as_str() {
            "removed" => {
                if let Some(iid) = opt_resolve_issue_cell(&cells, 1, shape, cx.id_map) {
                    state.issues.remove(&iid);
                }
            }
            "added" | "modified" => {
                let from_iid = opt_resolve_issue_cell(&cells, 1, shape, cx.id_map);
                let mut issue = issue_from_cells(&cells, 2, shape, cx.id_map);
                if let Some(prev) = from_iid.and_then(|id| state.issues.remove(&id)) {
                    if !shape.has_v7 {
                        copy_issue_hot_fields(&prev, &mut issue);
                    }
                    issue.labels = prev.labels;
                }
                state.issues.insert(issue.id, issue);
            }
            _ => {}
        }
    }

    let issue_col = shape.issue_col();
    cx.apply_sorted_vec_diff(
        "labels",
        &format!(
            "SELECT diff_type, from_{issue_col}, from_label, to_{issue_col}, to_label \
             FROM dolt_diff_labels(?1, ?2)"
        ),
        &mut state.issues,
        opt_resolve_issue_cell,
        |issue| &mut issue.labels,
    )
}

fn saved_views_changed(conn: &Connection, refs: &[Value; 2]) -> Result<bool, ExportError> {
    let state_changed = !query_or_missing(
        conn,
        "saved_view_state",
        "SELECT 1 FROM dolt_diff_saved_view_state(?1, ?2) LIMIT 1",
        refs,
    )?
    .is_empty();
    if state_changed {
        return Ok(true);
    }
    Ok(!query_or_missing(
        conn,
        "saved_views",
        "SELECT 1 FROM dolt_diff_saved_views(?1, ?2) LIMIT 1",
        refs,
    )?
    .is_empty())
}

fn workflow_status_from_cells(cells: &Cells<'_>, offset: usize) -> WorkflowStatus {
    WorkflowStatus {
        key: cells.text(offset),
        name: cells.text(offset + 1),
        category: cells.text(offset + 2),
    }
}

fn project_from_cells(
    cells: &Cells<'_>,
    offset: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> ProjectRow {
    let key = cells.text(offset + 1);
    let id = if shape.has_v6 {
        cells.int(offset)
    } else {
        id_map.alloc_project(&key)
    };
    ProjectRow {
        id,
        key,
        old_keys: Vec::new(),
        name: cells.text(offset + 2),
        repository: cells.opt_text(offset + 3),
        default_branch: cells.text(offset + 4),
        moves: cells.text(offset + 5),
        extra: cells.text(offset + 6),
        statuses: Vec::new(),
        next_number: cells.int(offset + 7),
        bound_since: cells.opt_int(offset + 8),
    }
}

fn read_statuses_at(
    conn: &Connection,
    hash: &str,
    col: &str,
    param: &Value,
) -> Result<Vec<WorkflowStatus>, ExportError> {
    Ok(query_or_missing(
        conn,
        "statuses",
        &format!(
            "SELECT key, name, category FROM dolt_at_statuses('{hash}') \
             WHERE {col} = ? ORDER BY position, key"
        ),
        std::slice::from_ref(param),
    )?
    .iter()
    .map(|row| workflow_status_from_cells(&Cells(row), 0))
    .collect())
}

fn push_sorted_unique(items: &mut Vec<String>, item: String) {
    if !items.contains(&item) {
        items.push(item);
        items.sort();
    }
}

fn issue_from_cells(
    cells: &Cells<'_>,
    offset: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> IssueRow {
    let number = cells.int(offset + 2);
    let (id, project_id, parent_id) = if shape.has_v6 {
        (
            cells.int(offset),
            cells.int(offset + 1),
            cells.opt_int(offset + 7),
        )
    } else {
        let text_id = cells.text(offset);
        let project_key = cells.text(offset + 1);
        let (id, project_id, _) = id_map.alloc_issue(&text_id, Some(&project_key), Some(number));
        let parent_id = cells
            .opt_text(offset + 7)
            .map(|parent| id_map.alloc_issue(&parent, None, None).0);
        (id, project_id, parent_id)
    };
    IssueRow {
        id,
        project_id,
        number,
        title: cells.text(offset + 3),
        status: cells.text(offset + 4),
        priority: cells.int(offset + 5),
        assignee: cells.opt_text(offset + 6),
        parent_id,
        milestone: cells.opt_text(offset + 8),
        sort_order: clean_f64(cells.real(offset + 9)),
        due: cells.opt_text(offset + 10),
        description: cells.opt_text(offset + 11),
        acceptance: cells.opt_text(offset + 12),
        evidence: cells.opt_text(offset + 13),
        labels: Vec::new(),
        claim: claim_from_cells(cells, offset + 14),
        revision: cells.int(offset + 19),
        client_key: cells.opt_text(offset + 20),
        client_request: cells.opt_text(offset + 21),
        created_by: cells.text(offset + 22),
        created_at: cells.text(offset + 23),
        updated_at: cells.text(offset + 24),
        last_claim_branch: cells.opt_text(offset + 25),
        last_claim_seq: cells.opt_int(offset + 26),
        last_landing_seq: cells.opt_int(offset + 27),
    }
}

fn claim_from_cells(cells: &Cells<'_>, offset: usize) -> Option<ClaimRow> {
    cells.opt_text(offset).map(|holder| ClaimRow {
        holder,
        key: cells.text(offset + 1),
        branch: cells.text(offset + 2),
        worktree: cells.text(offset + 3),
        since: cells.text(offset + 4),
    })
}

fn note_from_cells(
    cells: &Cells<'_>,
    offset: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> NoteRow {
    NoteRow {
        issue_id: resolve_issue_cell(cells, offset, shape, id_map),
        number: cells.int(offset + 1),
        text: cells.text(offset + 2),
        author: cells.text(offset + 3),
        at: cells.text(offset + 4),
    }
}

fn relation_from_cells(
    cells: &Cells<'_>,
    offset: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> RelationRow {
    RelationRow {
        source_id: resolve_issue_cell(cells, offset, shape, id_map),
        kind: cells.text(offset + 1),
        target_id: resolve_issue_cell(cells, offset + 2, shape, id_map),
    }
}

fn source_from_cells(
    cells: &Cells<'_>,
    offset: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> SourceRow {
    SourceRow {
        issue_id: resolve_issue_cell(cells, offset, shape, id_map),
        project_id: resolve_project_cell(cells, offset + 1, shape, id_map),
        name: cells.text(offset + 2),
        key: cells.text(offset + 3),
        finished_evidence: cells.opt_text(offset + 4),
    }
}

fn imported_link_from_cells(
    cells: &Cells<'_>,
    offset: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> ImportedLinkRow {
    ImportedLinkRow {
        issue_id: resolve_issue_cell(cells, offset, shape, id_map),
        kind: cells.text(offset + 1),
        id: cells.text(offset + 2),
    }
}

fn git_landing_from_cells(
    cells: &Cells<'_>,
    offset: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> GitLandingRow {
    GitLandingRow {
        issue_id: resolve_issue_cell(cells, offset, shape, id_map),
        git_commit: cells.text(offset + 1),
        project_id: resolve_project_cell(cells, offset + 2, shape, id_map),
        branch: cells.opt_text(offset + 3),
        landed_in: cells.text(offset + 4),
    }
}

fn resolve_issue_cell(
    cells: &Cells<'_>,
    index: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> i64 {
    if shape.has_v6 {
        cells.int(index)
    } else {
        id_map.alloc_issue(&cells.text(index), None, None).0
    }
}

fn opt_resolve_issue_cell(
    cells: &Cells<'_>,
    index: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> Option<i64> {
    if shape.has_v6 {
        cells.opt_int(index)
    } else {
        cells
            .opt_text(index)
            .map(|text| id_map.alloc_issue(&text, None, None).0)
    }
}

fn resolve_project_cell(
    cells: &Cells<'_>,
    index: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> i64 {
    if shape.has_v6 {
        cells.int(index)
    } else {
        id_map.alloc_project(&cells.text(index))
    }
}

fn opt_resolve_project_cell(
    cells: &Cells<'_>,
    index: usize,
    shape: SchemaShape,
    id_map: &mut IdMap,
) -> Option<i64> {
    if shape.has_v6 {
        cells.opt_int(index)
    } else {
        cells.opt_text(index).map(|key| id_map.alloc_project(&key))
    }
}

fn clean_f64(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

struct Cells<'r>(&'r Row);

impl Cells<'_> {
    fn get_val(&self, index: usize) -> Option<&Value> {
        self.0.get(index)
    }

    fn opt_text(&self, index: usize) -> Option<String> {
        match self.get_val(index)? {
            Value::Text(text) => Some(text.clone()),
            Value::Integer(number) => Some(number.to_string()),
            Value::Real(number) => Some(number.to_string()),
            Value::Null | Value::Blob(_) => None,
        }
    }

    fn text(&self, index: usize) -> String {
        self.opt_text(index).unwrap_or_default()
    }

    fn opt_int(&self, index: usize) -> Option<i64> {
        self.get_val(index)?.as_i64()
    }

    fn int(&self, index: usize) -> i64 {
        self.opt_int(index).unwrap_or_default()
    }

    fn real(&self, index: usize) -> f64 {
        self.get_val(index)
            .and_then(Value::as_f64)
            .unwrap_or_default()
    }
}
