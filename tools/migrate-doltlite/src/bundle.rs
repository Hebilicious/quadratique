use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};

use serde::{Deserialize, Serialize};

pub const BUNDLE_FORMAT: &str = "quadratique-bundle";
pub const BUNDLE_VERSION: u32 = 1;
pub const TARGET_SCHEMA_VERSION: i64 = 1;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum BundleRecord {
    Meta(BundleMeta),
    State(Box<StateRecord>),
    Event(Box<BundleEvent>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BundleMeta {
    pub format: String,
    pub version: u32,
    pub schema_version: i64,
    pub source_engine: String,
    pub source_schema_version: i64,
    pub event_count: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub head_commit_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BundleEvent {
    pub seq: i64,
    pub commit_id: String,
    pub schema_version: i64,
    pub at: String,
    pub author: String,
    pub operation: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worktree: Option<String>,
    pub patch: Patch,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Bundle {
    pub meta: BundleMeta,
    pub state: FullState,
    pub events: Vec<BundleEvent>,
}

fn write_record<W: Write>(writer: &mut W, record: &BundleRecord) -> Result<(), String> {
    serde_json::to_writer(&mut *writer, record).map_err(|error| error.to_string())?;
    writer.write_all(b"\n").map_err(|error| error.to_string())
}

fn read_record<R: BufRead>(
    lines: &mut std::io::Lines<R>,
    missing: &str,
) -> Result<BundleRecord, String> {
    let line = lines
        .next()
        .ok_or_else(|| missing.to_owned())?
        .map_err(|error| error.to_string())?;
    serde_json::from_str::<BundleRecord>(&line).map_err(|error| error.to_string())
}

impl Bundle {
    pub fn write_jsonl<W: Write>(&self, mut writer: W) -> Result<(), String> {
        write_record(&mut writer, &BundleRecord::Meta(self.meta.clone()))?;
        write_record(
            &mut writer,
            &BundleRecord::State(Box::new(self.state.to_record())),
        )?;
        for event in &self.events {
            write_record(&mut writer, &BundleRecord::Event(Box::new(event.clone())))?;
        }
        writer.flush().map_err(|error| error.to_string())
    }

    pub fn read_jsonl<R: BufRead>(reader: R) -> Result<Self, String> {
        let mut lines = reader.lines();
        let BundleRecord::Meta(meta) = read_record(&mut lines, "bundle is empty")? else {
            return Err("first bundle line must be meta".to_owned());
        };
        if meta.format != BUNDLE_FORMAT {
            return Err(format!("unsupported bundle format: {}", meta.format));
        }
        if meta.version != BUNDLE_VERSION {
            return Err(format!("unsupported bundle version: {}", meta.version));
        }

        let BundleRecord::State(state_record) =
            read_record(&mut lines, "bundle missing state line")?
        else {
            return Err("second bundle line must be state".to_owned());
        };
        let state = FullState::try_from(*state_record)?;

        let mut events = Vec::with_capacity(meta.event_count);
        for line in lines {
            let line = line.map_err(|error| error.to_string())?;
            if line.trim().is_empty() {
                continue;
            }
            let BundleRecord::Event(event) =
                serde_json::from_str::<BundleRecord>(&line).map_err(|error| error.to_string())?
            else {
                return Err("expected event record after state line".to_owned());
            };
            let expected_seq = events.len() as i64 + 1;
            if event.seq != expected_seq {
                return Err(format!(
                    "expected event seq {expected_seq}, got {}",
                    event.seq
                ));
            }
            events.push(*event);
        }

        if events.len() != meta.event_count {
            return Err(format!(
                "meta event_count ({}) does not match parsed events ({})",
                meta.event_count,
                events.len()
            ));
        }
        Ok(Self {
            meta,
            state,
            events,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldDiff<T> {
    pub before: T,
    pub after: T,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(bound(deserialize = "T: Deserialize<'de>"))]
pub struct RowDelta<T> {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<T>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<T>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkflowStatus {
    pub key: String,
    pub name: String,
    pub category: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectRow {
    pub id: i64,
    pub key: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub old_keys: Vec<String>,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<String>,
    pub default_branch: String,
    pub moves: String,
    pub extra: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub statuses: Vec<WorkflowStatus>,
    pub next_number: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_since: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectFieldsDiff {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<FieldDiff<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub old_keys: Option<FieldDiff<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<FieldDiff<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repository: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_branch: Option<FieldDiff<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves: Option<FieldDiff<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extra: Option<FieldDiff<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub statuses: Option<FieldDiff<Vec<WorkflowStatus>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_number: Option<FieldDiff<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_since: Option<FieldDiff<Option<i64>>>,
}

impl ProjectFieldsDiff {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ProjectPatch {
    Create {
        project: Box<ProjectRow>,
    },
    Update {
        id: i64,
        #[serde(flatten)]
        fields: Box<ProjectFieldsDiff>,
    },
    Delete {
        project: Box<ProjectRow>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimRow {
    pub holder: String,
    pub key: String,
    pub branch: String,
    pub worktree: String,
    pub since: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssueRow {
    pub id: i64,
    pub project_id: i64,
    pub number: i64,
    pub title: String,
    pub status: String,
    pub priority: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<String>,
    pub sort_order: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub labels: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<ClaimRow>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_claim_branch: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_claim_seq: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_landing_seq: Option<i64>,
    pub revision: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_key: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_request: Option<String>,
    pub created_by: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct IssueFieldsDiff {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<FieldDiff<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub number: Option<FieldDiff<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<FieldDiff<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub status: Option<FieldDiff<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub priority: Option<FieldDiff<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub assignee: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_id: Option<FieldDiff<Option<i64>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub milestone: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sort_order: Option<FieldDiff<f64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub due: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub labels: Option<FieldDiff<Vec<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub claim: Option<FieldDiff<Option<ClaimRow>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_claim_branch: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_claim_seq: Option<FieldDiff<Option<i64>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_landing_seq: Option<FieldDiff<Option<i64>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<FieldDiff<i64>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_key: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub client_request: Option<FieldDiff<Option<String>>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_by: Option<FieldDiff<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub created_at: Option<FieldDiff<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub updated_at: Option<FieldDiff<String>>,
}

impl IssueFieldsDiff {
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum IssuePatch {
    Create {
        issue: Box<IssueRow>,
    },
    Update {
        id: i64,
        #[serde(flatten)]
        fields: Box<IssueFieldsDiff>,
    },
    Delete {
        issue: Box<IssueRow>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NoteRow {
    pub issue_id: i64,
    pub number: i64,
    pub text: String,
    pub author: String,
    pub at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct RelationRow {
    pub source_id: i64,
    pub kind: String,
    pub target_id: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceRow {
    pub issue_id: i64,
    pub project_id: i64,
    pub name: String,
    pub key: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_evidence: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ImportedLinkRow {
    pub issue_id: i64,
    pub kind: String,
    pub id: String,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct GitLandingRow {
    pub issue_id: i64,
    pub git_commit: String,
    pub project_id: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    pub landed_in: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedViewRow {
    pub id: String,
    pub name: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_key: Option<String>,
    pub filter: String,
    pub position: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedViewsState {
    pub next_id: i64,
    pub revision: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub views: Vec<SavedViewRow>,
}

impl Default for SavedViewsState {
    fn default() -> Self {
        Self {
            next_id: 1,
            revision: 0,
            views: Vec::new(),
        }
    }
}

impl SavedViewsState {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Patch {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ProjectPatch>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<IssuePatch>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<RowDelta<NoteRow>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations_added: Vec<RelationRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations_removed: Vec<RelationRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<RowDelta<SourceRow>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_links_added: Vec<ImportedLinkRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_links_removed: Vec<ImportedLinkRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_relations_added: Vec<RelationRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_relations_removed: Vec<RelationRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub git_landings_added: Vec<GitLandingRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub git_landings_removed: Vec<GitLandingRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held_merges_added: Vec<i64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held_merges_removed: Vec<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_views: Option<FieldDiff<SavedViewsState>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StateRecord {
    pub seq: i64,
    pub schema_version: i64,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub projects: Vec<ProjectRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub issues: Vec<IssueRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<NoteRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub relations: Vec<RelationRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sources: Vec<SourceRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_links: Vec<ImportedLinkRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub imported_relations: Vec<RelationRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub git_landings: Vec<GitLandingRow>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub held_merges: Vec<i64>,
    #[serde(default, skip_serializing_if = "SavedViewsState::is_default")]
    pub saved_views: SavedViewsState,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FullState {
    pub seq: i64,
    pub schema_version: i64,
    pub projects: BTreeMap<i64, ProjectRow>,
    pub issues: BTreeMap<i64, IssueRow>,
    pub notes: BTreeMap<(i64, i64), NoteRow>,
    pub relations: BTreeSet<RelationRow>,
    pub sources: BTreeMap<i64, SourceRow>,
    pub imported_links: BTreeSet<ImportedLinkRow>,
    pub imported_relations: BTreeSet<RelationRow>,
    pub git_landings: BTreeSet<GitLandingRow>,
    pub held_merges: BTreeSet<i64>,
    pub saved_views: SavedViewsState,
}

impl Default for FullState {
    fn default() -> Self {
        Self {
            seq: 0,
            schema_version: TARGET_SCHEMA_VERSION,
            projects: BTreeMap::new(),
            issues: BTreeMap::new(),
            notes: BTreeMap::new(),
            relations: BTreeSet::new(),
            sources: BTreeMap::new(),
            imported_links: BTreeSet::new(),
            imported_relations: BTreeSet::new(),
            git_landings: BTreeSet::new(),
            held_merges: BTreeSet::new(),
            saved_views: SavedViewsState::default(),
        }
    }
}

fn collect_unique_map<K: Ord, V>(
    items: Vec<V>,
    key_of: impl Fn(&V) -> K,
    label: &str,
) -> Result<BTreeMap<K, V>, String> {
    let mut map = BTreeMap::new();
    for item in items {
        if map.insert(key_of(&item), item).is_some() {
            return Err(format!("duplicate {label} in bundle state"));
        }
    }
    Ok(map)
}

impl TryFrom<StateRecord> for FullState {
    type Error = String;

    fn try_from(record: StateRecord) -> Result<Self, Self::Error> {
        let projects = collect_unique_map(record.projects, |p| p.id, "project id")?;
        let issues = collect_unique_map(record.issues, |i| i.id, "issue id")?;
        let notes = collect_unique_map(record.notes, |n| (n.issue_id, n.number), "note key")?;
        let sources = collect_unique_map(record.sources, |s| s.issue_id, "source issue_id")?;
        Ok(Self {
            seq: record.seq,
            schema_version: record.schema_version,
            projects,
            issues,
            notes,
            relations: record.relations.into_iter().collect(),
            sources,
            imported_links: record.imported_links.into_iter().collect(),
            imported_relations: record.imported_relations.into_iter().collect(),
            git_landings: record.git_landings.into_iter().collect(),
            held_merges: record.held_merges.into_iter().collect(),
            saved_views: record.saved_views,
        })
    }
}

macro_rules! field_diff {
    ($before:expr, $after:expr) => {
        if $before != $after {
            Some(FieldDiff {
                before: $before.clone(),
                after: $after.clone(),
            })
        } else {
            None
        }
    };
}

macro_rules! apply_field {
    ($target:expr, $diff:expr, $forward:expr) => {
        if let Some(diff) = $diff {
            $target = if $forward {
                diff.after.clone()
            } else {
                diff.before.clone()
            };
        }
    };
}

impl FullState {
    pub fn to_record(&self) -> StateRecord {
        StateRecord {
            seq: self.seq,
            schema_version: self.schema_version,
            projects: self.projects.values().cloned().collect(),
            issues: self.issues.values().cloned().collect(),
            notes: self.notes.values().cloned().collect(),
            relations: self.relations.iter().cloned().collect(),
            sources: self.sources.values().cloned().collect(),
            imported_links: self.imported_links.iter().cloned().collect(),
            imported_relations: self.imported_relations.iter().cloned().collect(),
            git_landings: self.git_landings.iter().cloned().collect(),
            held_merges: self.held_merges.iter().copied().collect(),
            saved_views: self.saved_views.clone(),
        }
    }

    pub fn apply_forward(&mut self, patch: &Patch) -> Result<(), String> {
        self.apply_direction(patch, true)?;
        self.seq += 1;
        Ok(())
    }

    pub fn apply_backward(&mut self, patch: &Patch) -> Result<(), String> {
        self.apply_direction(patch, false)?;
        self.seq -= 1;
        Ok(())
    }

    fn apply_direction(&mut self, patch: &Patch, forward: bool) -> Result<(), String> {
        apply_entity_patches(
            &mut self.projects,
            &patch.projects,
            forward,
            "project",
            |change| match change {
                ProjectPatch::Create { project } => (project.id, EntityOp::Create(project)),
                ProjectPatch::Delete { project } => (project.id, EntityOp::Delete(project)),
                ProjectPatch::Update { id, fields } => (*id, EntityOp::Update(fields)),
            },
            |row, fields, forward| {
                apply_field!(row.key, &fields.key, forward);
                apply_field!(row.old_keys, &fields.old_keys, forward);
                apply_field!(row.name, &fields.name, forward);
                apply_field!(row.repository, &fields.repository, forward);
                apply_field!(row.default_branch, &fields.default_branch, forward);
                apply_field!(row.moves, &fields.moves, forward);
                apply_field!(row.extra, &fields.extra, forward);
                apply_field!(row.statuses, &fields.statuses, forward);
                apply_field!(row.next_number, &fields.next_number, forward);
                apply_field!(row.bound_since, &fields.bound_since, forward);
            },
        )?;

        apply_entity_patches(
            &mut self.issues,
            &patch.issues,
            forward,
            "issue",
            |change| match change {
                IssuePatch::Create { issue } => (issue.id, EntityOp::Create(issue)),
                IssuePatch::Delete { issue } => (issue.id, EntityOp::Delete(issue)),
                IssuePatch::Update { id, fields } => (*id, EntityOp::Update(fields)),
            },
            |row, fields, forward| {
                apply_field!(row.project_id, &fields.project_id, forward);
                apply_field!(row.number, &fields.number, forward);
                apply_field!(row.title, &fields.title, forward);
                apply_field!(row.status, &fields.status, forward);
                apply_field!(row.priority, &fields.priority, forward);
                apply_field!(row.assignee, &fields.assignee, forward);
                apply_field!(row.parent_id, &fields.parent_id, forward);
                apply_field!(row.milestone, &fields.milestone, forward);
                apply_field!(row.sort_order, &fields.sort_order, forward);
                apply_field!(row.due, &fields.due, forward);
                apply_field!(row.description, &fields.description, forward);
                apply_field!(row.acceptance, &fields.acceptance, forward);
                apply_field!(row.evidence, &fields.evidence, forward);
                apply_field!(row.labels, &fields.labels, forward);
                apply_field!(row.claim, &fields.claim, forward);
                apply_field!(row.last_claim_branch, &fields.last_claim_branch, forward);
                apply_field!(row.last_claim_seq, &fields.last_claim_seq, forward);
                apply_field!(row.last_landing_seq, &fields.last_landing_seq, forward);
                apply_field!(row.revision, &fields.revision, forward);
                apply_field!(row.client_key, &fields.client_key, forward);
                apply_field!(row.client_request, &fields.client_request, forward);
                apply_field!(row.created_by, &fields.created_by, forward);
                apply_field!(row.created_at, &fields.created_at, forward);
                apply_field!(row.updated_at, &fields.updated_at, forward);
            },
        )?;

        apply_row_deltas(&mut self.notes, &patch.notes, forward, |note| {
            (note.issue_id, note.number)
        });
        apply_set(
            &mut self.relations,
            &patch.relations_added,
            &patch.relations_removed,
            forward,
        );
        apply_row_deltas(&mut self.sources, &patch.sources, forward, |source| {
            source.issue_id
        });
        apply_set(
            &mut self.imported_links,
            &patch.imported_links_added,
            &patch.imported_links_removed,
            forward,
        );
        apply_set(
            &mut self.imported_relations,
            &patch.imported_relations_added,
            &patch.imported_relations_removed,
            forward,
        );
        apply_set(
            &mut self.git_landings,
            &patch.git_landings_added,
            &patch.git_landings_removed,
            forward,
        );
        apply_set(
            &mut self.held_merges,
            &patch.held_merges_added,
            &patch.held_merges_removed,
            forward,
        );
        apply_field!(self.saved_views, &patch.saved_views, forward);
        Ok(())
    }
}

enum EntityOp<'a, R, F> {
    Create(&'a R),
    Update(&'a F),
    Delete(&'a R),
}

fn apply_entity_patches<'a, R: Clone + 'a, F: 'a, P: 'a>(
    map: &mut BTreeMap<i64, R>,
    patches: &'a [P],
    forward: bool,
    kind: &str,
    unpack: fn(&'a P) -> (i64, EntityOp<'a, R, F>),
    apply_fields: fn(&mut R, &'a F, bool),
) -> Result<(), String> {
    for patch in patches {
        let (id, op) = unpack(patch);
        match op {
            EntityOp::Create(row) => apply_create_delete(map, id, row, forward, kind)?,
            EntityOp::Delete(row) => apply_create_delete(map, id, row, !forward, kind)?,
            EntityOp::Update(fields) => {
                let row = map
                    .get_mut(&id)
                    .ok_or_else(|| format!("missing {kind} {id} for patch"))?;
                apply_fields(row, fields, forward);
            }
        }
    }
    Ok(())
}

fn apply_create_delete<K: Ord, V: Clone>(
    map: &mut BTreeMap<K, V>,
    key: K,
    row: &V,
    insert: bool,
    kind: &str,
) -> Result<(), String> {
    if insert {
        if map.insert(key, row.clone()).is_some() {
            return Err(format!("duplicate {kind} insert during replay"));
        }
    } else if map.remove(&key).is_none() {
        return Err(format!("missing {kind} delete during replay"));
    }
    Ok(())
}

fn apply_row_deltas<K: Ord, V: Clone>(
    map: &mut BTreeMap<K, V>,
    deltas: &[RowDelta<V>],
    forward: bool,
    key_of: fn(&V) -> K,
) {
    for delta in deltas {
        let target = if forward { &delta.after } else { &delta.before };
        if let Some(row) = target {
            map.insert(key_of(row), row.clone());
        } else if let Some(other) = delta.before.as_ref().or(delta.after.as_ref()) {
            map.remove(&key_of(other));
        }
    }
}

fn apply_set<T: Ord + Clone>(set: &mut BTreeSet<T>, added: &[T], removed: &[T], forward: bool) {
    let (to_add, to_remove) = if forward {
        (added, removed)
    } else {
        (removed, added)
    };
    for item in to_remove {
        set.remove(item);
    }
    for item in to_add {
        set.insert(item.clone());
    }
}

pub fn diff_states(before: &FullState, after: &FullState) -> Patch {
    let projects = diff_map_entries(
        &before.projects,
        &after.projects,
        |_, after_row| ProjectPatch::Create {
            project: Box::new(after_row.clone()),
        },
        |&id, before_row, after_row| {
            let fields = diff_project_fields(before_row, after_row);
            (!fields.is_empty()).then(|| ProjectPatch::Update {
                id,
                fields: Box::new(fields),
            })
        },
        |_, before_row| ProjectPatch::Delete {
            project: Box::new(before_row.clone()),
        },
    );

    let issues = diff_map_entries(
        &before.issues,
        &after.issues,
        |_, after_row| IssuePatch::Create {
            issue: Box::new(after_row.clone()),
        },
        |&id, before_row, after_row| {
            let fields = diff_issue_fields(before_row, after_row);
            (!fields.is_empty()).then(|| IssuePatch::Update {
                id,
                fields: Box::new(fields),
            })
        },
        |_, before_row| IssuePatch::Delete {
            issue: Box::new(before_row.clone()),
        },
    );

    let (relations_added, relations_removed) = diff_sets(&before.relations, &after.relations);
    let (imported_links_added, imported_links_removed) =
        diff_sets(&before.imported_links, &after.imported_links);
    let (imported_relations_added, imported_relations_removed) =
        diff_sets(&before.imported_relations, &after.imported_relations);
    let (git_landings_added, git_landings_removed) =
        diff_sets(&before.git_landings, &after.git_landings);
    let (held_merges_added, held_merges_removed) =
        diff_sets(&before.held_merges, &after.held_merges);

    Patch {
        projects,
        issues,
        notes: diff_maps(&before.notes, &after.notes),
        relations_added,
        relations_removed,
        sources: diff_maps(&before.sources, &after.sources),
        imported_links_added,
        imported_links_removed,
        imported_relations_added,
        imported_relations_removed,
        git_landings_added,
        git_landings_removed,
        held_merges_added,
        held_merges_removed,
        saved_views: field_diff!(before.saved_views, after.saved_views),
    }
}

fn diff_project_fields(before: &ProjectRow, after: &ProjectRow) -> ProjectFieldsDiff {
    ProjectFieldsDiff {
        key: field_diff!(before.key, after.key),
        old_keys: field_diff!(before.old_keys, after.old_keys),
        name: field_diff!(before.name, after.name),
        repository: field_diff!(before.repository, after.repository),
        default_branch: field_diff!(before.default_branch, after.default_branch),
        moves: field_diff!(before.moves, after.moves),
        extra: field_diff!(before.extra, after.extra),
        statuses: field_diff!(before.statuses, after.statuses),
        next_number: field_diff!(before.next_number, after.next_number),
        bound_since: field_diff!(before.bound_since, after.bound_since),
    }
}

fn diff_issue_fields(before: &IssueRow, after: &IssueRow) -> IssueFieldsDiff {
    let sort_order = if before.sort_order.to_bits() != after.sort_order.to_bits() {
        Some(FieldDiff {
            before: before.sort_order,
            after: after.sort_order,
        })
    } else {
        None
    };
    IssueFieldsDiff {
        project_id: field_diff!(before.project_id, after.project_id),
        number: field_diff!(before.number, after.number),
        title: field_diff!(before.title, after.title),
        status: field_diff!(before.status, after.status),
        priority: field_diff!(before.priority, after.priority),
        assignee: field_diff!(before.assignee, after.assignee),
        parent_id: field_diff!(before.parent_id, after.parent_id),
        milestone: field_diff!(before.milestone, after.milestone),
        sort_order,
        due: field_diff!(before.due, after.due),
        description: field_diff!(before.description, after.description),
        acceptance: field_diff!(before.acceptance, after.acceptance),
        evidence: field_diff!(before.evidence, after.evidence),
        labels: field_diff!(before.labels, after.labels),
        claim: field_diff!(before.claim, after.claim),
        last_claim_branch: field_diff!(before.last_claim_branch, after.last_claim_branch),
        last_claim_seq: field_diff!(before.last_claim_seq, after.last_claim_seq),
        last_landing_seq: field_diff!(before.last_landing_seq, after.last_landing_seq),
        revision: field_diff!(before.revision, after.revision),
        client_key: field_diff!(before.client_key, after.client_key),
        client_request: field_diff!(before.client_request, after.client_request),
        created_by: field_diff!(before.created_by, after.created_by),
        created_at: field_diff!(before.created_at, after.created_at),
        updated_at: field_diff!(before.updated_at, after.updated_at),
    }
}

fn diff_map_entries<K: Ord, V: PartialEq, P>(
    before: &BTreeMap<K, V>,
    after: &BTreeMap<K, V>,
    on_insert: impl Fn(&K, &V) -> P,
    on_modify: impl Fn(&K, &V, &V) -> Option<P>,
    on_delete: impl Fn(&K, &V) -> P,
) -> Vec<P> {
    let mut out = Vec::new();
    for (key, after_row) in after {
        match before.get(key) {
            None => out.push(on_insert(key, after_row)),
            Some(before_row) if before_row != after_row => {
                if let Some(patch) = on_modify(key, before_row, after_row) {
                    out.push(patch);
                }
            }
            Some(_) => {}
        }
    }
    for (key, before_row) in before {
        if !after.contains_key(key) {
            out.push(on_delete(key, before_row));
        }
    }
    out
}

fn diff_maps<K: Ord, V: Clone + PartialEq>(
    before: &BTreeMap<K, V>,
    after: &BTreeMap<K, V>,
) -> Vec<RowDelta<V>> {
    diff_map_entries(
        before,
        after,
        |_, after_row| RowDelta {
            before: None,
            after: Some(after_row.clone()),
        },
        |_, before_row, after_row| {
            Some(RowDelta {
                before: Some(before_row.clone()),
                after: Some(after_row.clone()),
            })
        },
        |_, before_row| RowDelta {
            before: Some(before_row.clone()),
            after: None,
        },
    )
}

fn diff_sets<T: Ord + Clone>(before: &BTreeSet<T>, after: &BTreeSet<T>) -> (Vec<T>, Vec<T>) {
    let added = after.difference(before).cloned().collect();
    let removed = before.difference(after).cloned().collect();
    (added, removed)
}
