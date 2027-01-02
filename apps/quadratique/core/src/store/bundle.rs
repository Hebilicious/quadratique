use std::collections::{BTreeMap, BTreeSet};
use std::io::{BufRead, Write};

use serde::{Deserialize, Serialize};

use super::backend::{Cells, SqlBackend, SqlValue, text_param};
use super::error::StoreError;
use super::json;
use super::types::{Claim, IssueRecord, Project, Workflow, WorkflowStatus as StoreWorkflowStatus};

pub const BUNDLE_FORMAT: &str = "quadratique-bundle";
pub const BUNDLE_VERSION: u32 = 1;
pub const TARGET_SCHEMA_VERSION: i64 = super::migrate::SCHEMA_VERSION;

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

fn write_record<W: Write>(writer: &mut W, record: &BundleRecord) -> Result<(), StoreError> {
    serde_json::to_writer(&mut *writer, record)
        .map_err(|error| StoreError::Bundle(error.to_string()))?;
    writer.write_all(b"\n")?;
    Ok(())
}

fn read_record<R: BufRead>(
    lines: &mut std::io::Lines<R>,
    missing: &str,
) -> Result<BundleRecord, StoreError> {
    let line = lines
        .next()
        .ok_or_else(|| StoreError::Bundle(missing.to_owned()))??;
    serde_json::from_str::<BundleRecord>(&line)
        .map_err(|error| StoreError::Bundle(error.to_string()))
}

fn read_meta<R: BufRead>(lines: &mut std::io::Lines<R>) -> Result<BundleMeta, StoreError> {
    let BundleRecord::Meta(meta) = read_record(lines, "bundle is empty")? else {
        return Err(StoreError::Bundle(
            "first bundle line must be meta".to_owned(),
        ));
    };
    if meta.format != BUNDLE_FORMAT {
        return Err(StoreError::Bundle(format!(
            "unsupported bundle format: {}",
            meta.format
        )));
    }
    if meta.version != BUNDLE_VERSION {
        return Err(StoreError::Bundle(format!(
            "unsupported bundle version: {}",
            meta.version
        )));
    }
    Ok(meta)
}

fn read_bundle_events<R: BufRead>(
    lines: std::io::Lines<R>,
    expected_count: usize,
    mut decode: impl FnMut(&str, i64) -> Result<BundleEvent, StoreError>,
) -> Result<Vec<BundleEvent>, StoreError> {
    let mut events = Vec::with_capacity(expected_count);
    for line in lines {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let expected_seq = events.len() as i64 + 1;
        let event = decode(&line, expected_seq)?;
        if event.seq != expected_seq {
            return Err(StoreError::Bundle(format!(
                "expected event seq {expected_seq}, got {}",
                event.seq
            )));
        }
        events.push(event);
    }
    if events.len() != expected_count {
        return Err(StoreError::Bundle(format!(
            "meta event_count ({expected_count}) does not match parsed events ({})",
            events.len()
        )));
    }
    Ok(events)
}

impl Bundle {
    pub fn write_jsonl<W: Write>(&self, mut writer: W) -> Result<(), StoreError> {
        write_record(&mut writer, &BundleRecord::Meta(self.meta.clone()))?;
        write_record(
            &mut writer,
            &BundleRecord::State(Box::new(self.state.to_record())),
        )?;
        for event in &self.events {
            write_record(&mut writer, &BundleRecord::Event(Box::new(event.clone())))?;
        }
        writer.flush()?;
        Ok(())
    }

    pub fn read_header<R: BufRead>(
        reader: R,
    ) -> Result<(BundleMeta, FullState, std::io::Lines<R>), StoreError> {
        let mut lines = reader.lines();
        let meta = read_meta(&mut lines)?;

        let BundleRecord::State(state_record) =
            read_record(&mut lines, "bundle missing state line")?
        else {
            return Err(StoreError::Bundle(
                "second bundle line must be state".to_owned(),
            ));
        };
        let state = FullState::try_from(*state_record)?;
        Ok((meta, state, lines))
    }

    pub fn read_jsonl<R: BufRead>(reader: R) -> Result<Self, StoreError> {
        Self::read_jsonl_with(reader, TARGET_SCHEMA_VERSION, super::migrate::MIGRATIONS)
    }

    pub fn read_jsonl_with<R: BufRead>(
        reader: R,
        target_schema: i64,
        migrations: &[super::migrate::Migration],
    ) -> Result<Self, StoreError> {
        let mut lines = reader.lines();
        let meta = read_meta(&mut lines)?;
        if meta.schema_version < 1 || meta.schema_version > target_schema {
            return Err(StoreError::Bundle(format!(
                "unsupported bundle schema_version {}, supported 1..={target_schema}",
                meta.schema_version
            )));
        }

        let state_line = lines
            .next()
            .ok_or_else(|| StoreError::Bundle("bundle missing state line".to_owned()))??;

        if meta.schema_version == target_schema {
            let BundleRecord::State(state_record) =
                serde_json::from_str::<BundleRecord>(&state_line)
                    .map_err(|error| StoreError::Bundle(error.to_string()))?
            else {
                return Err(StoreError::Bundle(
                    "second bundle line must be state".to_owned(),
                ));
            };
            let state = FullState::try_from(*state_record)?;
            let events = read_bundle_events(lines, meta.event_count, |line, _| {
                let BundleRecord::Event(event) = serde_json::from_str::<BundleRecord>(line)
                    .map_err(|error| StoreError::Bundle(error.to_string()))?
                else {
                    return Err(StoreError::Bundle(
                        "expected event record after state line".to_owned(),
                    ));
                };
                Ok(*event)
            })?;
            return Ok(Self {
                meta,
                state,
                events,
            });
        }

        let state_value: serde_json::Value = serde_json::from_str(&state_line)
            .map_err(|error| StoreError::Bundle(error.to_string()))?;
        if state_value.get("type").and_then(serde_json::Value::as_str) != Some("state") {
            return Err(StoreError::Bundle(
                "second bundle line must be state".to_owned(),
            ));
        }
        let raw_state_schema = state_value
            .get("schema_version")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| StoreError::Bundle("bundle state missing schema_version".to_owned()))?;
        if raw_state_schema != meta.schema_version {
            return Err(StoreError::Bundle(format!(
                "bundle state schema_version ({raw_state_schema}) does not match meta ({})",
                meta.schema_version
            )));
        }
        let raw_state_seq = state_value
            .get("seq")
            .and_then(serde_json::Value::as_i64)
            .ok_or_else(|| StoreError::Bundle("bundle state missing seq".to_owned()))?;
        if raw_state_seq != meta.event_count as i64 {
            return Err(StoreError::Bundle(format!(
                "bundle state seq ({raw_state_seq}) does not match event count ({})",
                meta.event_count
            )));
        }

        #[derive(Deserialize)]
        struct RawBundleEvent {
            #[serde(rename = "type")]
            kind: String,
            seq: i64,
            commit_id: String,
            schema_version: i64,
            at: String,
            author: String,
            operation: String,
            #[serde(default)]
            reason: Option<String>,
            #[serde(default)]
            branch: Option<String>,
            #[serde(default)]
            worktree: Option<String>,
            patch: serde_json::Value,
        }

        let meta_schema = meta.schema_version;
        let mut replayed = FullState {
            schema_version: target_schema,
            ..FullState::default()
        };
        let events = read_bundle_events(lines, meta.event_count, |line, _| {
            let raw: RawBundleEvent = serde_json::from_str(line)
                .map_err(|error| StoreError::Bundle(error.to_string()))?;
            if raw.kind != "event" {
                return Err(StoreError::Bundle(
                    "expected event record after state line".to_owned(),
                ));
            }
            if raw.schema_version < 1 || raw.schema_version > meta_schema {
                return Err(StoreError::Bundle(format!(
                    "event {} has schema_version {}, expected 1..={meta_schema}",
                    raw.seq, raw.schema_version
                )));
            }
            let patch = super::migrate::upcast_patch_value(
                raw.schema_version,
                target_schema,
                raw.patch,
                migrations,
            )?;
            replayed.apply_forward(&patch)?;
            Ok(BundleEvent {
                seq: raw.seq,
                commit_id: raw.commit_id,
                schema_version: target_schema,
                at: raw.at,
                author: raw.author,
                operation: raw.operation,
                reason: raw.reason,
                branch: raw.branch,
                worktree: raw.worktree,
                patch,
            })
        })?;

        if let Ok(state_record) = serde_json::from_value::<StateRecord>(state_value.clone()) {
            let parsed_state = FullState::try_from(state_record)?;
            let raw_snap = parsed_state.to_board_snapshot();
            let snap_json = serde_json::to_value(&raw_snap)
                .map_err(|error| StoreError::Bundle(error.to_string()))?;
            let upcasted_snap = super::migrate::upcast_snapshot_json(
                meta.schema_version,
                target_schema,
                snap_json,
                migrations,
            )?;
            let details_match = parsed_state.notes == replayed.notes
                && parsed_state.imported_links == replayed.imported_links
                && parsed_state.git_landings == replayed.git_landings
                && parsed_state.issues.len() == replayed.issues.len()
                && parsed_state.issues.iter().all(|(id, row)| {
                    replayed.issues.get(id).is_some_and(|rep| {
                        row.description == rep.description
                            && row.acceptance == rep.acceptance
                            && row.evidence == rep.evidence
                    })
                });
            if upcasted_snap != replayed.to_board_snapshot() || !details_match {
                return Err(StoreError::Bundle(
                    "replaying upcasted bundle events does not match upcasted bundle state"
                        .to_owned(),
                ));
            }
        } else {
            let project_count = state_value
                .get("projects")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            let issue_count = state_value
                .get("issues")
                .and_then(serde_json::Value::as_array)
                .map_or(0, Vec::len);
            if project_count != replayed.projects.len() || issue_count != replayed.issues.len() {
                return Err(StoreError::Bundle(
                    "upcasted bundle state counts disagree with replayed events".to_owned(),
                ));
            }
        }

        let mut meta = meta;
        meta.schema_version = target_schema;
        Ok(Self {
            meta,
            state: replayed,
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

impl From<&StoreWorkflowStatus> for WorkflowStatus {
    fn from(status: &StoreWorkflowStatus) -> Self {
        Self {
            key: status.key.clone(),
            name: status.name.clone(),
            category: status.category.clone(),
        }
    }
}

impl From<&WorkflowStatus> for StoreWorkflowStatus {
    fn from(status: &WorkflowStatus) -> Self {
        Self {
            key: status.key.clone(),
            name: status.name.clone(),
            category: status.category.clone(),
        }
    }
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub remote: Option<String>,
    pub default_branch: String,
    pub moves: String,
    pub extra: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub statuses: Vec<WorkflowStatus>,
    pub next_number: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bound_since: Option<i64>,
}

impl ProjectRow {
    pub(crate) fn to_project(&self) -> Project {
        Project {
            id: self.id,
            key: self.key.clone(),
            old_keys: self.old_keys.clone(),
            name: self.name.clone(),
            repository: self.repository.clone(),
            remote: self.remote.clone(),
            default_branch: self.default_branch.clone(),
            extra: self.extra.clone(),
            workflow: Workflow {
                statuses: self
                    .statuses
                    .iter()
                    .map(StoreWorkflowStatus::from)
                    .collect(),
                moves: self.moves.clone(),
            },
        }
    }

    pub(crate) fn status_category(&self, status_key: &str) -> Option<&str> {
        self.statuses
            .iter()
            .find(|status| status.key == status_key)
            .map(|status| status.category.as_str())
    }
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
    pub remote: Option<FieldDiff<Option<String>>>,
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

    pub fn has_visible_change(&self) -> bool {
        self.key.is_some()
            || self.old_keys.is_some()
            || self.name.is_some()
            || self.repository.is_some()
            || self.remote.is_some()
            || self.default_branch.is_some()
            || self.moves.is_some()
            || self.extra.is_some()
            || self.statuses.is_some()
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

impl ProjectPatch {
    pub(crate) fn has_visible_change(&self) -> bool {
        match self {
            ProjectPatch::Create { .. } | ProjectPatch::Delete { .. } => true,
            ProjectPatch::Update { fields, .. } => fields.has_visible_change(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ClaimRow {
    pub holder: String,
    pub key: String,
    pub branch: String,
    pub worktree: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub machine: Option<String>,
    pub since: String,
}

impl ClaimRow {
    pub(crate) fn to_claim(&self) -> Claim {
        Claim {
            holder: self.holder.clone(),
            branch: self.branch.clone(),
            worktree: self.worktree.clone(),
            machine: self.machine.clone(),
            since: self.since.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SlimIssue {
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

impl SlimIssue {
    pub(crate) fn to_issue_record(
        &self,
        projects: &BTreeMap<i64, ProjectRow>,
        issues: &BTreeMap<i64, SlimIssue>,
        description: Option<String>,
        acceptance: Option<String>,
        evidence: Option<String>,
    ) -> Option<IssueRecord> {
        let project = projects.get(&self.project_id)?;
        let parent = self.parent_id.and_then(|pid| {
            let par = issues.get(&pid)?;
            let p_par = projects.get(&par.project_id)?;
            Some(format!("{}-{}", p_par.key, par.number))
        });
        let category = project.status_category(&self.status).map(ToOwned::to_owned);
        Some(IssueRecord {
            row_id: self.id,
            project_id: self.project_id,
            id: format!("{}-{}", project.key, self.number),
            project: project.key.clone(),
            number: self.number,
            title: self.title.clone(),
            status: self.status.clone(),
            category,
            priority: self.priority,
            labels: self.labels.clone(),
            assignee: self.assignee.clone(),
            parent,
            milestone: self.milestone.clone(),
            order: self.sort_order,
            due: self.due.clone(),
            description,
            acceptance,
            evidence,
            claim: self.claim.as_ref().map(ClaimRow::to_claim),
            revision: self.revision,
            created_by: self.created_by.clone(),
            created_at: self.created_at.clone(),
            updated_at: self.updated_at.clone(),
        })
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssueRow {
    #[serde(flatten)]
    pub slim: SlimIssue,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub acceptance: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub evidence: Option<String>,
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

impl Patch {
    pub fn is_empty(&self) -> bool {
        self.projects.is_empty()
            && self.issues.is_empty()
            && self.notes.is_empty()
            && self.relations_added.is_empty()
            && self.relations_removed.is_empty()
            && self.sources.is_empty()
            && self.imported_links_added.is_empty()
            && self.imported_links_removed.is_empty()
            && self.imported_relations_added.is_empty()
            && self.imported_relations_removed.is_empty()
            && self.git_landings_added.is_empty()
            && self.git_landings_removed.is_empty()
            && self.held_merges_added.is_empty()
            && self.held_merges_removed.is_empty()
            && self.saved_views.is_none()
    }

    pub fn subjects(&self) -> (BTreeSet<i64>, BTreeSet<i64>) {
        let mut issues = BTreeSet::new();
        let mut projects = BTreeSet::new();

        for patch in &self.projects {
            if !patch.has_visible_change() {
                continue;
            }
            match patch {
                ProjectPatch::Create { project } | ProjectPatch::Delete { project } => {
                    projects.insert(project.id);
                }
                ProjectPatch::Update { id, .. } => {
                    projects.insert(*id);
                }
            }
        }
        for patch in &self.issues {
            match patch {
                IssuePatch::Create { issue } | IssuePatch::Delete { issue } => {
                    issues.insert(issue.slim.id);
                }
                IssuePatch::Update { id, .. } => {
                    issues.insert(*id);
                }
            }
        }
        for note in &self.notes {
            if let Some(row) = note.after.as_ref().or(note.before.as_ref()) {
                issues.insert(row.issue_id);
            }
        }
        for rel in self.relations_added.iter().chain(&self.relations_removed) {
            issues.insert(rel.source_id);
            issues.insert(rel.target_id);
        }
        for source in &self.sources {
            if let Some(row) = source.after.as_ref().or(source.before.as_ref()) {
                issues.insert(row.issue_id);
            }
        }
        for link in self
            .imported_links_added
            .iter()
            .chain(&self.imported_links_removed)
        {
            issues.insert(link.issue_id);
        }
        for landing in self
            .git_landings_added
            .iter()
            .chain(&self.git_landings_removed)
        {
            issues.insert(landing.issue_id);
        }

        (issues, projects)
    }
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
) -> Result<BTreeMap<K, V>, StoreError> {
    let mut map = BTreeMap::new();
    for item in items {
        if map.insert(key_of(&item), item).is_some() {
            return Err(StoreError::Bundle(format!(
                "duplicate {label} in bundle state"
            )));
        }
    }
    Ok(map)
}

impl TryFrom<StateRecord> for FullState {
    type Error = StoreError;

    fn try_from(record: StateRecord) -> Result<Self, Self::Error> {
        let projects = collect_unique_map(record.projects, |p| p.id, "project id")?;
        let issues = collect_unique_map(record.issues, |i| i.slim.id, "issue id")?;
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

pub(crate) fn apply_project_patches(
    projects: &mut BTreeMap<i64, ProjectRow>,
    patches: &[ProjectPatch],
    forward: bool,
) -> Result<(), StoreError> {
    apply_entity_patches(
        projects,
        patches,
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
            apply_field!(row.remote, &fields.remote, forward);
            apply_field!(row.default_branch, &fields.default_branch, forward);
            apply_field!(row.moves, &fields.moves, forward);
            apply_field!(row.extra, &fields.extra, forward);
            apply_field!(row.statuses, &fields.statuses, forward);
            apply_field!(row.next_number, &fields.next_number, forward);
            apply_field!(row.bound_since, &fields.bound_since, forward);
        },
    )
}

pub(crate) fn apply_slim_issue_fields(
    row: &mut SlimIssue,
    fields: &IssueFieldsDiff,
    forward: bool,
) {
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
}

pub(crate) fn apply_slim_issue_patches(
    issues: &mut BTreeMap<i64, SlimIssue>,
    patches: &[IssuePatch],
    forward: bool,
) -> Result<(), StoreError> {
    apply_entity_patches(
        issues,
        patches,
        forward,
        "issue",
        |change| match change {
            IssuePatch::Create { issue } => (issue.slim.id, EntityOp::Create(&issue.slim)),
            IssuePatch::Delete { issue } => (issue.slim.id, EntityOp::Delete(&issue.slim)),
            IssuePatch::Update { id, fields } => (*id, EntityOp::Update(fields)),
        },
        apply_slim_issue_fields,
    )
}

pub(crate) trait ReplayState {
    fn set_seq(&mut self, seq: i64);
    fn apply_forward_patch(&mut self, patch: &Patch) -> Result<(), StoreError>;
}

impl ReplayState for FullState {
    fn set_seq(&mut self, seq: i64) {
        self.seq = seq;
    }

    fn apply_forward_patch(&mut self, patch: &Patch) -> Result<(), StoreError> {
        self.apply_forward(patch)
    }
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

    pub fn to_board_snapshot(&self) -> super::snapshot::BoardSnapshot {
        super::snapshot::BoardSnapshot {
            seq: self.seq,
            schema_version: self.schema_version,
            projects: self.projects.clone(),
            issues: self
                .issues
                .iter()
                .map(|(&id, row)| (id, row.slim.clone()))
                .collect(),
            relations: self.relations.clone(),
            sources: self.sources.clone(),
            imported_relations: self.imported_relations.clone(),
            held_merges: self.held_merges.clone(),
            saved_views: self.saved_views.clone(),
        }
    }

    pub fn apply_forward(&mut self, patch: &Patch) -> Result<(), StoreError> {
        self.apply_direction(patch, true)?;
        self.seq += 1;
        Ok(())
    }

    fn apply_direction(&mut self, patch: &Patch, forward: bool) -> Result<(), StoreError> {
        apply_project_patches(&mut self.projects, &patch.projects, forward)?;

        apply_entity_patches(
            &mut self.issues,
            &patch.issues,
            forward,
            "issue",
            |change| match change {
                IssuePatch::Create { issue } => (issue.slim.id, EntityOp::Create(issue)),
                IssuePatch::Delete { issue } => (issue.slim.id, EntityOp::Delete(issue)),
                IssuePatch::Update { id, fields } => (*id, EntityOp::Update(fields)),
            },
            |row, fields, forward| {
                apply_slim_issue_fields(&mut row.slim, fields, forward);
                apply_field!(row.description, &fields.description, forward);
                apply_field!(row.acceptance, &fields.acceptance, forward);
                apply_field!(row.evidence, &fields.evidence, forward);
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

pub(crate) enum EntityOp<'a, R, F> {
    Create(&'a R),
    Update(&'a F),
    Delete(&'a R),
}

pub(crate) fn apply_entity_patches<'a, R: Clone + 'a, F: 'a, P: 'a>(
    map: &mut BTreeMap<i64, R>,
    patches: &'a [P],
    forward: bool,
    kind: &str,
    unpack: fn(&'a P) -> (i64, EntityOp<'a, R, F>),
    apply_fields: fn(&mut R, &'a F, bool),
) -> Result<(), StoreError> {
    for patch in patches {
        let (id, op) = unpack(patch);
        match op {
            EntityOp::Create(row) => apply_create_delete(map, id, row, forward, kind)?,
            EntityOp::Delete(row) => apply_create_delete(map, id, row, !forward, kind)?,
            EntityOp::Update(fields) => {
                let row = map
                    .get_mut(&id)
                    .ok_or_else(|| StoreError::Corrupt(format!("missing {kind} {id} for patch")))?;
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
) -> Result<(), StoreError> {
    if insert {
        if map.insert(key, row.clone()).is_some() {
            return Err(StoreError::Corrupt(format!(
                "duplicate {kind} insert during replay"
            )));
        }
    } else if map.remove(&key).is_none() {
        return Err(StoreError::Corrupt(format!(
            "missing {kind} delete during replay"
        )));
    }
    Ok(())
}

pub(crate) fn apply_row_deltas<K: Ord, V: Clone>(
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

pub(crate) fn apply_set<T: Ord + Clone>(
    set: &mut BTreeSet<T>,
    added: &[T],
    removed: &[T],
    forward: bool,
) {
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

pub(crate) fn diff_project_fields(before: &ProjectRow, after: &ProjectRow) -> ProjectFieldsDiff {
    ProjectFieldsDiff {
        key: field_diff!(before.key, after.key),
        old_keys: field_diff!(before.old_keys, after.old_keys),
        name: field_diff!(before.name, after.name),
        repository: field_diff!(before.repository, after.repository),
        remote: field_diff!(before.remote, after.remote),
        default_branch: field_diff!(before.default_branch, after.default_branch),
        moves: field_diff!(before.moves, after.moves),
        extra: field_diff!(before.extra, after.extra),
        statuses: field_diff!(before.statuses, after.statuses),
        next_number: field_diff!(before.next_number, after.next_number),
        bound_since: field_diff!(before.bound_since, after.bound_since),
    }
}

pub(crate) fn diff_issue_fields(before: &IssueRow, after: &IssueRow) -> IssueFieldsDiff {
    let sort_order = if before.slim.sort_order.to_bits() != after.slim.sort_order.to_bits() {
        Some(FieldDiff {
            before: before.slim.sort_order,
            after: after.slim.sort_order,
        })
    } else {
        None
    };
    IssueFieldsDiff {
        project_id: field_diff!(before.slim.project_id, after.slim.project_id),
        number: field_diff!(before.slim.number, after.slim.number),
        title: field_diff!(before.slim.title, after.slim.title),
        status: field_diff!(before.slim.status, after.slim.status),
        priority: field_diff!(before.slim.priority, after.slim.priority),
        assignee: field_diff!(before.slim.assignee, after.slim.assignee),
        parent_id: field_diff!(before.slim.parent_id, after.slim.parent_id),
        milestone: field_diff!(before.slim.milestone, after.slim.milestone),
        sort_order,
        due: field_diff!(before.slim.due, after.slim.due),
        description: field_diff!(before.description, after.description),
        acceptance: field_diff!(before.acceptance, after.acceptance),
        evidence: field_diff!(before.evidence, after.evidence),
        labels: field_diff!(before.slim.labels, after.slim.labels),
        claim: field_diff!(before.slim.claim, after.slim.claim),
        last_claim_branch: field_diff!(before.slim.last_claim_branch, after.slim.last_claim_branch),
        last_claim_seq: field_diff!(before.slim.last_claim_seq, after.slim.last_claim_seq),
        last_landing_seq: field_diff!(before.slim.last_landing_seq, after.slim.last_landing_seq),
        revision: field_diff!(before.slim.revision, after.slim.revision),
        client_key: field_diff!(before.slim.client_key, after.slim.client_key),
        client_request: field_diff!(before.slim.client_request, after.slim.client_request),
        created_by: field_diff!(before.slim.created_by, after.slim.created_by),
        created_at: field_diff!(before.slim.created_at, after.slim.created_at),
        updated_at: field_diff!(before.slim.updated_at, after.slim.updated_at),
    }
}

pub(crate) fn parse_labels_json(text: &str) -> Result<Vec<String>, StoreError> {
    let mut labels: Vec<String> = serde_json::from_str(text)
        .map_err(|error| StoreError::Corrupt(format!("invalid labels JSON {text:?}: {error}")))?;
    labels.sort();
    labels.dedup();
    Ok(labels)
}

pub(crate) fn encode_labels_json(labels: &[String]) -> String {
    let sorted: BTreeSet<&str> = labels.iter().map(String::as_str).collect();
    serde_json::Value::from(
        sorted
            .into_iter()
            .map(ToOwned::to_owned)
            .collect::<Vec<_>>(),
    )
    .to_string()
}

pub(crate) fn read_project_row(
    backend: &dyn SqlBackend,
    project_id: i64,
) -> Result<Option<ProjectRow>, StoreError> {
    let Some(row) = backend.query_one(
        "SELECT id, key, name, repository, remote, default_branch, moves, extra, next_number, bound_since \
         FROM projects WHERE id = ?",
        &[project_id.into()],
    )?
    else {
        return Ok(None);
    };
    let cells = Cells(&row);
    let old_keys = backend
        .query(
            "SELECT key FROM project_old_keys WHERE project_id = ? ORDER BY key",
            &[project_id.into()],
        )?
        .iter()
        .map(|row| Cells(row).text(0))
        .collect();
    let statuses = backend
        .query(
            "SELECT key, name, category FROM statuses WHERE project_id = ? ORDER BY position",
            &[project_id.into()],
        )?
        .iter()
        .map(|row| {
            let cells = Cells(row);
            WorkflowStatus {
                key: cells.text(0),
                name: cells.text(1),
                category: cells.text(2),
            }
        })
        .collect();
    Ok(Some(ProjectRow {
        id: cells.int(0),
        key: cells.text(1),
        old_keys,
        name: cells.text(2),
        repository: cells.opt_text(3),
        remote: cells.opt_text(4),
        default_branch: cells.text(5),
        moves: cells.text(6),
        extra: cells.text(7),
        statuses,
        next_number: cells.int(8),
        bound_since: cells.opt_int(9),
    }))
}

pub(crate) fn read_all_projects(
    backend: &dyn SqlBackend,
) -> Result<BTreeMap<i64, ProjectRow>, StoreError> {
    let mut projects = BTreeMap::new();
    for row in backend.query(
        "SELECT id, key, name, repository, remote, default_branch, moves, extra, next_number, bound_since \
         FROM projects ORDER BY id",
        &[],
    )? {
        let cells = Cells(&row);
        let id = cells.int(0);
        projects.insert(
            id,
            ProjectRow {
                id,
                key: cells.text(1),
                old_keys: Vec::new(),
                name: cells.text(2),
                repository: cells.opt_text(3),
                remote: cells.opt_text(4),
                default_branch: cells.text(5),
                moves: cells.text(6),
                extra: cells.text(7),
                statuses: Vec::new(),
                next_number: cells.int(8),
                bound_since: cells.opt_int(9),
            },
        );
    }
    for row in backend.query(
        "SELECT project_id, key FROM project_old_keys ORDER BY project_id, key",
        &[],
    )? {
        let cells = Cells(&row);
        if let Some(project) = projects.get_mut(&cells.int(0)) {
            project.old_keys.push(cells.text(1));
        }
    }
    for row in backend.query(
        "SELECT project_id, key, name, category FROM statuses ORDER BY project_id, position",
        &[],
    )? {
        let cells = Cells(&row);
        if let Some(project) = projects.get_mut(&cells.int(0)) {
            project.statuses.push(WorkflowStatus {
                key: cells.text(1),
                name: cells.text(2),
                category: cells.text(3),
            });
        }
    }
    Ok(projects)
}

const SLIM_ISSUE_COLS: &str = "id, project_id, number, title, status, priority, assignee, \
     parent_id, milestone, sort_order, due, labels, claim_holder, claim_key, claim_branch, \
     claim_worktree, claim_since, last_claim_branch, last_claim_seq, last_landing_seq, \
     revision, client_key, client_request, created_by, created_at, updated_at, claim_machine";

fn slim_issue_from_cells(cells: &Cells<'_>) -> Result<SlimIssue, StoreError> {
    let claim = cells.opt_text(12).map(|holder| ClaimRow {
        holder,
        key: cells.text(13),
        branch: cells.text(14),
        worktree: cells.text(15),
        machine: cells.opt_text(26),
        since: cells.text(16),
    });
    Ok(SlimIssue {
        id: cells.int(0),
        project_id: cells.int(1),
        number: cells.int(2),
        title: cells.text(3),
        status: cells.text(4),
        priority: cells.int(5),
        assignee: cells.opt_text(6),
        parent_id: cells.opt_int(7),
        milestone: cells.opt_text(8),
        sort_order: cells.real(9),
        due: cells.opt_text(10),
        labels: parse_labels_json(&cells.text(11))?,
        claim,
        last_claim_branch: cells.opt_text(17),
        last_claim_seq: cells.opt_int(18),
        last_landing_seq: cells.opt_int(19),
        revision: cells.int(20),
        client_key: cells.opt_text(21),
        client_request: cells.opt_text(22),
        created_by: cells.text(23),
        created_at: cells.text(24),
        updated_at: cells.text(25),
    })
}

pub(crate) fn read_slim_issue_by_project_number(
    backend: &dyn SqlBackend,
    project_id: i64,
    number: i64,
) -> Result<Option<SlimIssue>, StoreError> {
    let sql = format!("SELECT {SLIM_ISSUE_COLS} FROM issues WHERE project_id = ? AND number = ?");
    let Some(row) = backend.query_one(&sql, &[project_id.into(), number.into()])? else {
        return Ok(None);
    };
    slim_issue_from_cells(&Cells(&row)).map(Some)
}

pub(crate) fn read_issue_row(
    backend: &dyn SqlBackend,
    issue_id: i64,
) -> Result<Option<IssueRow>, StoreError> {
    let sql = format!(
        "SELECT {SLIM_ISSUE_COLS}, description, acceptance, evidence FROM issues WHERE id = ?"
    );
    let Some(row) = backend.query_one(&sql, &[issue_id.into()])? else {
        return Ok(None);
    };
    let cells = Cells(&row);
    Ok(Some(IssueRow {
        slim: slim_issue_from_cells(&cells)?,
        description: cells.opt_text(27),
        acceptance: cells.opt_text(28),
        evidence: cells.opt_text(29),
    }))
}

pub(crate) fn read_all_slim_issues(
    backend: &dyn SqlBackend,
) -> Result<BTreeMap<i64, SlimIssue>, StoreError> {
    let sql = format!("SELECT {SLIM_ISSUE_COLS} FROM issues ORDER BY id");
    let mut issues = BTreeMap::new();
    for row in backend.query(&sql, &[])? {
        let cells = Cells(&row);
        let slim = slim_issue_from_cells(&cells)?;
        issues.insert(slim.id, slim);
    }
    Ok(issues)
}

pub(crate) fn read_saved_views_state(
    backend: &dyn SqlBackend,
) -> Result<SavedViewsState, StoreError> {
    let state = backend
        .query_one("SELECT next_id, revision FROM saved_view_state", &[])?
        .ok_or_else(|| StoreError::Corrupt("saved_view_state has no row".to_owned()))?;
    let cells = Cells(&state);
    let next_id = cells.int(0);
    let revision = cells.int(1);
    let views = backend
        .query(
            "SELECT id, name, project_id, project_key, filter, position \
             FROM saved_views ORDER BY position",
            &[],
        )?
        .iter()
        .map(|row| {
            let cells = Cells(row);
            SavedViewRow {
                id: cells.text(0),
                name: cells.text(1),
                project_id: cells.opt_int(2),
                project_key: cells.opt_text(3),
                filter: cells.text(4),
                position: cells.int(5),
            }
        })
        .collect();
    Ok(SavedViewsState {
        next_id,
        revision,
        views,
    })
}

pub(crate) fn read_relations(
    backend: &dyn SqlBackend,
    table: &str,
) -> Result<BTreeSet<RelationRow>, StoreError> {
    let sql = format!(
        "SELECT source_id, kind, target_id FROM {table} ORDER BY source_id, kind, target_id"
    );
    Ok(backend
        .query(&sql, &[])?
        .iter()
        .map(|row| {
            let cells = Cells(row);
            RelationRow {
                source_id: cells.int(0),
                kind: cells.text(1),
                target_id: cells.int(2),
            }
        })
        .collect())
}

pub(crate) fn read_sources(
    backend: &dyn SqlBackend,
) -> Result<BTreeMap<i64, SourceRow>, StoreError> {
    Ok(backend
        .query(
            "SELECT issue_id, project_id, name, key, finished_evidence FROM sources ORDER BY issue_id",
            &[],
        )?
        .iter()
        .map(|row| {
            let cells = Cells(row);
            let src = SourceRow {
                issue_id: cells.int(0),
                project_id: cells.int(1),
                name: cells.text(2),
                key: cells.text(3),
                finished_evidence: cells.opt_text(4),
            };
            (src.issue_id, src)
        })
        .collect())
}

pub(crate) fn read_held_merges(backend: &dyn SqlBackend) -> Result<BTreeSet<i64>, StoreError> {
    Ok(backend
        .query("SELECT issue_id FROM held_merges ORDER BY issue_id", &[])?
        .iter()
        .map(|row| Cells(row).int(0))
        .collect())
}

pub(crate) fn read_full_state(
    backend: &dyn SqlBackend,
    seq: i64,
    schema_version: i64,
) -> Result<FullState, StoreError> {
    let projects = read_all_projects(backend)?;
    let mut issues = BTreeMap::new();
    let sql = format!(
        "SELECT {SLIM_ISSUE_COLS}, description, acceptance, evidence FROM issues ORDER BY id"
    );
    for row in backend.query(&sql, &[])? {
        let cells = Cells(&row);
        let slim = slim_issue_from_cells(&cells)?;
        let id = slim.id;
        issues.insert(
            id,
            IssueRow {
                slim,
                description: cells.opt_text(27),
                acceptance: cells.opt_text(28),
                evidence: cells.opt_text(29),
            },
        );
    }
    let notes = backend
        .query(
            "SELECT issue_id, number, text, author, at FROM notes ORDER BY issue_id, number",
            &[],
        )?
        .iter()
        .map(|row| {
            let cells = Cells(row);
            let note = NoteRow {
                issue_id: cells.int(0),
                number: cells.int(1),
                text: cells.text(2),
                author: cells.text(3),
                at: cells.text(4),
            };
            ((note.issue_id, note.number), note)
        })
        .collect();
    let relations = read_relations(backend, "relations")?;
    let sources = read_sources(backend)?;
    let imported_links = backend
        .query(
            "SELECT issue_id, kind, id FROM imported_links ORDER BY issue_id, kind, id",
            &[],
        )?
        .iter()
        .map(|row| {
            let cells = Cells(row);
            ImportedLinkRow {
                issue_id: cells.int(0),
                kind: cells.text(1),
                id: cells.text(2),
            }
        })
        .collect();
    let imported_relations = read_relations(backend, "imported_relations")?;
    let git_landings = backend
        .query(
            "SELECT issue_id, git_commit, project_id, branch, landed_in FROM git_landings ORDER BY issue_id, git_commit",
            &[],
        )?
        .iter()
        .map(|row| {
            let cells = Cells(row);
            GitLandingRow {
                issue_id: cells.int(0),
                git_commit: cells.text(1),
                project_id: cells.int(2),
                branch: cells.opt_text(3),
                landed_in: cells.text(4),
            }
        })
        .collect();
    let held_merges = read_held_merges(backend)?;
    let saved_views = read_saved_views_state(backend)?;

    Ok(FullState {
        seq,
        schema_version,
        projects,
        issues,
        notes,
        relations,
        sources,
        imported_links,
        imported_relations,
        git_landings,
        held_merges,
        saved_views,
    })
}

pub(crate) fn write_full_state(
    backend: &dyn SqlBackend,
    state: &FullState,
) -> Result<(), StoreError> {
    for project in state.projects.values() {
        backend.execute(
            "INSERT INTO projects (id, key, name, repository, remote, default_branch, moves, extra, next_number, bound_since) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                project.id.into(),
                project.key.as_str().into(),
                project.name.as_str().into(),
                text_param(project.repository.as_deref()),
                text_param(project.remote.as_deref()),
                project.default_branch.as_str().into(),
                json::canonical("moves", &project.moves)?.into(),
                json::canonical("extra", &project.extra)?.into(),
                project.next_number.into(),
                project.bound_since.map_or(SqlValue::Null, SqlValue::from),
            ],
        )?;
        for old_key in &project.old_keys {
            backend.execute(
                "INSERT INTO project_old_keys (key, project_id) VALUES (?, ?)",
                &[old_key.as_str().into(), project.id.into()],
            )?;
        }
        for (pos, status) in project.statuses.iter().enumerate() {
            backend.execute(
                "INSERT INTO statuses (project_id, key, name, category, position) VALUES (?, ?, ?, ?, ?)",
                &[
                    project.id.into(),
                    status.key.as_str().into(),
                    status.name.as_str().into(),
                    status.category.as_str().into(),
                    (pos as i64).into(),
                ],
            )?;
        }
    }

    for issue in state.issues.values() {
        let s = &issue.slim;
        let (ch, ck, cb, cw, cm, cs) = match &s.claim {
            Some(c) => (
                SqlValue::from(json::canonical("claim holder", &c.holder)?),
                SqlValue::from(c.key.as_str()),
                SqlValue::from(c.branch.as_str()),
                SqlValue::from(c.worktree.as_str()),
                text_param(c.machine.as_deref()),
                SqlValue::from(c.since.as_str()),
            ),
            None => (
                SqlValue::Null,
                SqlValue::Null,
                SqlValue::Null,
                SqlValue::Null,
                SqlValue::Null,
                SqlValue::Null,
            ),
        };
        backend.execute(
            "INSERT INTO issues (id, project_id, number, title, status, priority, assignee, parent_id, \
             milestone, sort_order, due, description, acceptance, evidence, labels, \
             claim_holder, claim_key, claim_branch, claim_worktree, claim_machine, claim_since, \
             last_claim_branch, last_claim_seq, last_landing_seq, \
             revision, client_key, client_request, created_by, created_at, updated_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
            &[
                s.id.into(),
                s.project_id.into(),
                s.number.into(),
                s.title.as_str().into(),
                s.status.as_str().into(),
                s.priority.into(),
                text_param(json::canonical_opt("assignee", s.assignee.as_deref())?.as_deref()),
                s.parent_id.map_or(SqlValue::Null, SqlValue::from),
                text_param(s.milestone.as_deref()),
                s.sort_order.into(),
                text_param(s.due.as_deref()),
                text_param(issue.description.as_deref()),
                text_param(issue.acceptance.as_deref()),
                text_param(issue.evidence.as_deref()),
                encode_labels_json(&s.labels).into(),
                ch,
                ck,
                cb,
                cw,
                cm,
                cs,
                text_param(s.last_claim_branch.as_deref()),
                s.last_claim_seq.map_or(SqlValue::Null, SqlValue::from),
                s.last_landing_seq.map_or(SqlValue::Null, SqlValue::from),
                s.revision.into(),
                text_param(s.client_key.as_deref()),
                text_param(
                    json::canonical_opt("client request", s.client_request.as_deref())?.as_deref(),
                ),
                json::canonical("created_by", &s.created_by)?.into(),
                s.created_at.as_str().into(),
                s.updated_at.as_str().into(),
            ],
        )?;
    }

    for note in state.notes.values() {
        backend.execute(
            "INSERT INTO notes (issue_id, number, text, author, at) VALUES (?, ?, ?, ?, ?)",
            &[
                note.issue_id.into(),
                note.number.into(),
                note.text.as_str().into(),
                json::canonical("note author", &note.author)?.into(),
                note.at.as_str().into(),
            ],
        )?;
    }
    for rel in &state.relations {
        backend.execute(
            "INSERT INTO relations (source_id, kind, target_id) VALUES (?, ?, ?)",
            &[
                rel.source_id.into(),
                rel.kind.as_str().into(),
                rel.target_id.into(),
            ],
        )?;
    }
    for src in state.sources.values() {
        backend.execute(
            "INSERT INTO sources (issue_id, project_id, name, key, finished_evidence) VALUES (?, ?, ?, ?, ?)",
            &[
                src.issue_id.into(),
                src.project_id.into(),
                src.name.as_str().into(),
                src.key.as_str().into(),
                text_param(src.finished_evidence.as_deref()),
            ],
        )?;
    }
    for link in &state.imported_links {
        backend.execute(
            "INSERT INTO imported_links (issue_id, kind, id) VALUES (?, ?, ?)",
            &[
                link.issue_id.into(),
                link.kind.as_str().into(),
                link.id.as_str().into(),
            ],
        )?;
    }
    for rel in &state.imported_relations {
        backend.execute(
            "INSERT INTO imported_relations (source_id, kind, target_id) VALUES (?, ?, ?)",
            &[
                rel.source_id.into(),
                rel.kind.as_str().into(),
                rel.target_id.into(),
            ],
        )?;
    }
    for landing in &state.git_landings {
        backend.execute(
            "INSERT INTO git_landings (issue_id, git_commit, project_id, branch, landed_in) VALUES (?, ?, ?, ?, ?)",
            &[
                landing.issue_id.into(),
                landing.git_commit.as_str().into(),
                landing.project_id.into(),
                text_param(landing.branch.as_deref()),
                landing.landed_in.as_str().into(),
            ],
        )?;
    }
    for &issue_id in &state.held_merges {
        backend.execute(
            "INSERT INTO held_merges (issue_id) VALUES (?)",
            &[issue_id.into()],
        )?;
    }
    backend.execute(
        "UPDATE saved_view_state SET next_id = ?, revision = ? WHERE one = 1",
        &[
            state.saved_views.next_id.into(),
            state.saved_views.revision.into(),
        ],
    )?;
    for view in &state.saved_views.views {
        backend.execute(
            "INSERT INTO saved_views (id, name, project_id, project_key, filter, position) VALUES (?, ?, ?, ?, ?, ?)",
            &[
                view.id.as_str().into(),
                view.name.as_str().into(),
                view.project_id.map_or(SqlValue::Null, SqlValue::from),
                text_param(view.project_key.as_deref()),
                view.filter.as_str().into(),
                view.position.into(),
            ],
        )?;
    }
    Ok(())
}

pub(crate) struct EventWrite<'a> {
    pub(crate) seq: i64,
    pub(crate) commit_id: &'a str,
    pub(crate) schema_version: i64,
    pub(crate) at: &'a str,
    pub(crate) author: &'a str,
    pub(crate) operation: &'a str,
    pub(crate) reason: Option<&'a str>,
    pub(crate) branch: Option<&'a str>,
    pub(crate) worktree: Option<&'a str>,
    pub(crate) patch_json: &'a str,
    pub(crate) delta_json: &'a str,
    pub(crate) subject_issues: &'a BTreeSet<i64>,
    pub(crate) subject_projects: &'a BTreeSet<i64>,
}

pub(crate) fn insert_event_with_subjects(
    backend: &dyn SqlBackend,
    event: &EventWrite<'_>,
) -> Result<(), StoreError> {
    backend.execute(
        "INSERT INTO events (seq, commit_id, schema_version, at, author, operation, reason, branch, worktree, patch, changed_delta) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        &[
            event.seq.into(),
            event.commit_id.into(),
            event.schema_version.into(),
            event.at.into(),
            event.author.into(),
            event.operation.into(),
            text_param(event.reason),
            text_param(event.branch),
            text_param(event.worktree),
            event.patch_json.into(),
            event.delta_json.into(),
        ],
    )?;
    for &issue_id in event.subject_issues {
        backend.execute(
            "INSERT INTO event_subjects (issue_id, seq) VALUES (?, ?)",
            &[issue_id.into(), event.seq.into()],
        )?;
    }
    for &project_id in event.subject_projects {
        backend.execute(
            "INSERT INTO event_project_subjects (project_id, seq) VALUES (?, ?)",
            &[project_id.into(), event.seq.into()],
        )?;
    }
    Ok(())
}
