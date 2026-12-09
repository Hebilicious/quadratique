use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::backend::{Cells, SqlValue, read_head_seq};
use super::bundle::{ClaimRow, Patch, ProjectPatch, ProjectRow, SlimIssue, read_relations};
use super::error::StoreError;
use super::saved_views::SavedViewList;
use super::snapshot::BoardSnapshot;
use super::types::{Claim, Commit, Project};
use super::view::{View, parse_issue_key_number};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChangedDelta {
    pub projects: Vec<ProjectDelta>,
    pub issues: Vec<IssueDelta>,
    pub relations_added: Vec<(i64, String, i64)>,
    pub relations_removed: Vec<(i64, String, i64)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub saved_views: Option<SavedViewList>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectDelta {
    pub project_id: i64,
    pub before: Option<Project>,
    pub after: Option<Project>,
    #[serde(default)]
    pub key_changed: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssueSnapshot {
    pub issue_id: i64,
    pub project_id: i64,
    pub number: i64,
    pub title: String,
    pub status: String,
    pub priority: i64,
    pub assignee: Option<String>,
    pub parent_id: Option<i64>,
    pub labels: Vec<String>,
    pub milestone: Option<String>,
    pub order: f64,
    pub due: Option<String>,
    pub claim: Option<Claim>,
    pub last_claim_branch: Option<String>,
    pub revision: i64,
    pub updated_at: String,
}

impl From<&SlimIssue> for IssueSnapshot {
    fn from(slim: &SlimIssue) -> Self {
        Self {
            issue_id: slim.id,
            project_id: slim.project_id,
            number: slim.number,
            title: slim.title.clone(),
            status: slim.status.clone(),
            priority: slim.priority,
            assignee: slim.assignee.clone(),
            parent_id: slim.parent_id,
            labels: slim.labels.clone(),
            milestone: slim.milestone.clone(),
            order: slim.sort_order,
            due: slim.due.clone(),
            claim: slim.claim.as_ref().map(ClaimRow::to_claim),
            last_claim_branch: slim.last_claim_branch.clone(),
            revision: slim.revision,
            updated_at: slim.updated_at.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct IssueDelta {
    pub issue_id: i64,
    pub before: Option<IssueSnapshot>,
    pub after: Option<IssueSnapshot>,
    pub fields: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct BoardSnapshotState {
    pub seq: i64,
    pub projects: BTreeMap<i64, Project>,
    pub issues: BTreeMap<i64, IssueSnapshot>,
    pub relations: BTreeSet<(i64, String, i64)>,
}

impl BoardSnapshotState {
    pub fn apply_forward(&mut self, delta: &ChangedDelta) {
        self.apply_direction(delta, true);
    }

    pub fn apply_backward(&mut self, delta: &ChangedDelta) {
        self.apply_direction(delta, false);
    }

    fn apply_direction(&mut self, delta: &ChangedDelta, forward: bool) {
        for change in &delta.projects {
            let target = if forward {
                &change.after
            } else {
                &change.before
            };
            match target {
                Some(project) => {
                    self.projects.insert(change.project_id, project.clone());
                }
                None => {
                    self.projects.remove(&change.project_id);
                }
            }
        }
        for change in &delta.issues {
            let target = if forward {
                &change.after
            } else {
                &change.before
            };
            match target {
                Some(issue) => {
                    self.issues.insert(change.issue_id, issue.clone());
                }
                None => {
                    self.issues.remove(&change.issue_id);
                }
            }
        }
        let (to_add, to_remove) = if forward {
            (&delta.relations_added, &delta.relations_removed)
        } else {
            (&delta.relations_removed, &delta.relations_added)
        };
        for relation in to_remove {
            self.relations.remove(relation);
        }
        for relation in to_add {
            self.relations.insert(relation.clone());
        }
    }

    pub fn resolve_project_id(&self, key: &str) -> Option<i64> {
        self.projects
            .values()
            .find(|project| project.key == key || project.old_keys.iter().any(|old| old == key))
            .map(|project| project.id)
    }

    pub fn resolve_issue_id(&self, display_id: &str) -> Option<i64> {
        let (key, number) = parse_issue_key_number(display_id)?;
        let project_id = self.resolve_project_id(key)?;
        self.issues
            .values()
            .find(|issue| issue.project_id == project_id && issue.number == number)
            .map(|issue| issue.issue_id)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeltaEntry {
    pub seq: i64,
    pub hash: String,
    pub at: String,
    pub author: String,
    pub operation: String,
    pub reason: Option<String>,
    pub delta: Option<ChangedDelta>,
}

impl DeltaEntry {
    pub fn from_commit(commit: Commit) -> Self {
        Self {
            seq: commit.seq,
            hash: commit.hash,
            at: commit.at,
            author: commit.author,
            operation: commit.operation,
            reason: commit.reason,
            delta: commit
                .delta
                .map(|delta| Arc::try_unwrap(delta).unwrap_or_else(|d| (*d).clone())),
        }
    }

    pub fn from_commit_ref(commit: &Commit) -> Self {
        Self {
            seq: commit.seq,
            hash: commit.hash.clone(),
            at: commit.at.clone(),
            author: commit.author.clone(),
            operation: commit.operation.clone(),
            reason: commit.reason.clone(),
            delta: commit.delta.as_deref().cloned(),
        }
    }
}

pub(crate) fn assemble_changed_delta<'a>(
    patch: &Patch,
    subject_issues: &BTreeSet<i64>,
    before_project: impl Fn(i64) -> Option<&'a ProjectRow>,
    after_project: impl Fn(i64) -> Option<&'a ProjectRow>,
    before_issue: impl Fn(i64) -> Option<&'a SlimIssue>,
    after_issue: impl Fn(i64) -> Option<&'a SlimIssue>,
    saved_views: Option<SavedViewList>,
) -> ChangedDelta {
    let mut projects = Vec::new();
    for change in &patch.projects {
        if !change.has_visible_change() {
            continue;
        }
        let project_id = match change {
            ProjectPatch::Create { project } | ProjectPatch::Delete { project } => project.id,
            ProjectPatch::Update { id, .. } => *id,
        };
        let before = before_project(project_id).map(ProjectRow::to_project);
        let after = after_project(project_id).map(ProjectRow::to_project);
        let key_changed = before
            .as_ref()
            .zip(after.as_ref())
            .is_some_and(|(was, now)| was.key != now.key);
        projects.push(ProjectDelta {
            project_id,
            before,
            after,
            key_changed,
        });
    }

    let mut issues = Vec::with_capacity(subject_issues.len());
    for &issue_id in subject_issues {
        issues.push(IssueDelta {
            issue_id,
            before: before_issue(issue_id).map(IssueSnapshot::from),
            after: after_issue(issue_id).map(IssueSnapshot::from),
            fields: super::history::patch_issue_field_names(patch, issue_id),
        });
    }

    ChangedDelta {
        projects,
        issues,
        relations_added: patch
            .relations_added
            .iter()
            .map(|r| (r.source_id, r.kind.clone(), r.target_id))
            .collect(),
        relations_removed: patch
            .relations_removed
            .iter()
            .map(|r| (r.source_id, r.kind.clone(), r.target_id))
            .collect(),
        saved_views,
    }
}

pub(crate) fn compute_from_replay(
    patch: &Patch,
    snap: &mut BoardSnapshot,
    operation: &str,
) -> Result<ChangedDelta, StoreError> {
    let mut before_projects: BTreeMap<i64, Option<ProjectRow>> = BTreeMap::new();
    for change in &patch.projects {
        let id = match change {
            ProjectPatch::Create { project } | ProjectPatch::Delete { project } => project.id,
            ProjectPatch::Update { id, .. } => *id,
        };
        before_projects.insert(id, snap.projects.get(&id).cloned());
    }
    let (subject_issues, _) = patch.subjects();
    let mut before_issues: BTreeMap<i64, Option<SlimIssue>> = BTreeMap::new();
    for &id in &subject_issues {
        before_issues.insert(id, snap.issues.get(&id).cloned());
    }

    snap.apply_forward(patch)?;

    let views = operation
        .starts_with("view.")
        .then(|| snap.to_saved_view_list());
    Ok(assemble_changed_delta(
        patch,
        &subject_issues,
        |id| before_projects.get(&id).and_then(|p| p.as_ref()),
        |id| snap.projects.get(&id),
        |id| before_issues.get(&id).and_then(|i| i.as_ref()),
        |id| snap.issues.get(&id),
        views,
    ))
}

impl View<'_> {
    pub fn board_snapshot(&self) -> Result<BoardSnapshotState, StoreError> {
        if let Some(snapshot) = self.historical_snapshot() {
            return Ok(snapshot.to_board_snapshot_state());
        }
        let seq = match self.bound() {
            Some(bound) => bound,
            None => read_head_seq(self.backend())?,
        };
        let projects = self
            .projects()?
            .into_iter()
            .map(|project| (project.id, project))
            .collect();
        let rows = self.rows(
            "SELECT id, project_id, number, title, status, priority, assignee, parent_id, \
             milestone, sort_order, due, labels, claim_holder, claim_branch, claim_worktree, claim_machine, \
             claim_since, last_claim_branch, revision, updated_at \
             FROM issues ORDER BY id",
            &[],
        )?;
        let mut issues = BTreeMap::new();
        for row in &rows {
            let cells = Cells(row);
            let claim = cells.opt_text(12).map(|holder| Claim {
                holder,
                branch: cells.text(13),
                worktree: cells.text(14),
                machine: cells.opt_text(15),
                since: cells.text(16),
            });
            let id = cells.int(0);
            issues.insert(
                id,
                IssueSnapshot {
                    issue_id: id,
                    project_id: cells.int(1),
                    number: cells.int(2),
                    title: cells.text(3),
                    status: cells.text(4),
                    priority: cells.int(5),
                    assignee: cells.opt_text(6),
                    parent_id: cells.opt_int(7),
                    milestone: cells.opt_text(8),
                    order: cells.real(9),
                    due: cells.opt_text(10),
                    labels: super::bundle::parse_labels_json(&cells.text(11))?,
                    claim,
                    last_claim_branch: cells.opt_text(17),
                    revision: cells.int(18),
                    updated_at: cells.text(19),
                },
            );
        }
        let relations = read_relations(self.backend(), "relations")?
            .into_iter()
            .map(|rel| (rel.source_id, rel.kind, rel.target_id))
            .collect();
        Ok(BoardSnapshotState {
            seq,
            projects,
            issues,
            relations,
        })
    }

    pub fn deltas_after(&self, seq: i64) -> Result<Vec<DeltaEntry>, StoreError> {
        self.deltas_where("seq > ?", &[seq.into()])
    }

    pub fn delta_at(&self, seq: i64) -> Result<Option<DeltaEntry>, StoreError> {
        Ok(self.deltas_where("seq = ?", &[seq.into()])?.pop())
    }

    fn deltas_where(
        &self,
        condition: &str,
        params: &[SqlValue],
    ) -> Result<Vec<DeltaEntry>, StoreError> {
        let sql = format!(
            "SELECT seq, commit_id, at, author, operation, reason, changed_delta \
             FROM events WHERE {condition} ORDER BY seq ASC"
        );
        self.rows(&sql, params)?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                let raw_delta = cells.text(6);
                let delta = if raw_delta.is_empty() {
                    None
                } else {
                    Some(serde_json::from_str(&raw_delta).map_err(|error| {
                        StoreError::Corrupt(format!("cannot decode changed delta: {error}"))
                    })?)
                };
                Ok(DeltaEntry {
                    seq: cells.int(0),
                    hash: cells.text(1),
                    at: cells.text(2),
                    author: cells.text(3),
                    operation: cells.text(4),
                    reason: cells.opt_text(5),
                    delta,
                })
            })
            .collect()
    }
}
