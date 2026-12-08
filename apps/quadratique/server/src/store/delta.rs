use std::collections::{BTreeMap, BTreeSet};

use doltlite::{Connection, Row, Value};
use serde::{Deserialize, Serialize};

use super::engine::{Cells, execute, query, query_one};
use super::error::StoreError;
use super::index::Subjects;
use super::message::Message;
use super::saved_views::SavedViewList;
use super::types::{Claim, Project};
use super::view::{View, commit_is_v7, parse_issue_key_number};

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

pub(crate) fn compute(
    connection: &Connection,
    parent: &str,
    hash: &str,
    subjects: &Subjects,
    operation: &str,
) -> Result<ChangedDelta, StoreError> {
    let before_view = (!parent.is_empty())
        .then(|| View::at_hash(connection, parent, true, commit_is_v7(connection, parent)));
    let after_view = View::at_hash(connection, hash, true, true);
    let history_view = View::now(connection);

    let (subject_issues, subject_projects) = match subjects {
        Subjects::V6 { issues, projects } => (issues, projects),
        Subjects::Legacy { .. } => {
            return Ok(ChangedDelta {
                projects: Vec::new(),
                issues: Vec::new(),
                relations_added: Vec::new(),
                relations_removed: Vec::new(),
                saved_views: None,
            });
        }
    };

    let mut projects = Vec::with_capacity(subject_projects.len());
    for &project_id in subject_projects {
        let before = match &before_view {
            Some(view) => view.project_by_id(project_id)?,
            None => None,
        };
        let after = after_view.project_by_id(project_id)?;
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
    for &(_, issue_id) in subject_issues {
        let before = match &before_view {
            Some(view) => issue_snapshot_by_id(view, issue_id)?,
            None => None,
        };
        let after = issue_snapshot_by_id(&after_view, issue_id)?;
        let fields = history_view.v6_issue_field_names(parent, hash, issue_id)?;
        issues.push(IssueDelta {
            issue_id,
            before,
            after,
            fields,
        });
    }

    let mut relations_added = Vec::new();
    let mut relations_removed = Vec::new();
    for row in query(
        connection,
        "SELECT from_source_id, from_kind, from_target_id, to_source_id, to_kind, to_target_id \
         FROM dolt_diff_relations(?1, ?2)",
        &[Value::from(parent), Value::from(hash)],
    )? {
        let cells = Cells(&row);
        if let (Some(src), Some(kind), Some(tgt)) =
            (cells.opt_int(0), cells.opt_text(1), cells.opt_int(2))
        {
            relations_removed.push((src, kind, tgt));
        }
        if let (Some(src), Some(kind), Some(tgt)) =
            (cells.opt_int(3), cells.opt_text(4), cells.opt_int(5))
        {
            relations_added.push((src, kind, tgt));
        }
    }

    let saved_views = if operation.starts_with("view.") {
        Some(after_view.saved_views()?)
    } else {
        None
    };

    Ok(ChangedDelta {
        projects,
        issues,
        relations_added,
        relations_removed,
        saved_views,
    })
}

pub(crate) fn record(
    connection: &Connection,
    seq: i64,
    delta: &ChangedDelta,
) -> Result<(), StoreError> {
    let json = serde_json::to_string(delta)
        .map_err(|error| StoreError::Corrupt(format!("cannot encode changed delta: {error}")))?;
    execute(
        connection,
        "INSERT OR REPLACE INTO commit_deltas (seq, delta) VALUES (?, ?)",
        &[seq.into(), json.into()],
    )?;
    Ok(())
}

impl View<'_> {
    pub fn board_snapshot(&self) -> Result<BoardSnapshotState, StoreError> {
        let seq = match self.bound() {
            Some(bound) => bound,
            None => self
                .row("SELECT coalesce(max(seq), 0) FROM commit_index", &[])?
                .map(|row| Cells(&row).int(0))
                .unwrap_or(0),
        };
        let projects = self
            .projects()?
            .into_iter()
            .map(|project| (project.id, project))
            .collect();
        let issues = issue_snapshots_where(self, "1", &[], None)?
            .into_iter()
            .map(|issue| (issue.issue_id, issue))
            .collect();
        let sql = format!(
            "SELECT source_id, kind, target_id FROM {} ORDER BY source_id, kind, target_id",
            self.table("relations")
        );
        let relations = self
            .rows(&sql, &[])?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                (cells.int(0), cells.text(1), cells.int(2))
            })
            .collect();
        Ok(BoardSnapshotState {
            seq,
            projects,
            issues,
            relations,
        })
    }

    pub fn deltas_after(&self, seq: i64) -> Result<Vec<DeltaEntry>, StoreError> {
        self.deltas_where("c.seq > ?", &[seq.into()])
    }

    pub fn delta_at(&self, seq: i64) -> Result<Option<DeltaEntry>, StoreError> {
        Ok(self.deltas_where("c.seq = ?", &[seq.into()])?.pop())
    }

    fn deltas_where(
        &self,
        condition: &str,
        params: &[Value],
    ) -> Result<Vec<DeltaEntry>, StoreError> {
        let has_table = query_one(
            self.connection,
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'commit_deltas'",
            &[],
        )?
        .is_some();
        let sql = if has_table {
            format!(
                "SELECT c.seq, c.hash, c.at, c.message, d.delta \
                 FROM commit_index c LEFT JOIN commit_deltas d ON d.seq = c.seq \
                 WHERE {condition} ORDER BY c.seq ASC"
            )
        } else {
            format!(
                "SELECT c.seq, c.hash, c.at, c.message, NULL \
                 FROM commit_index c WHERE {condition} ORDER BY c.seq ASC"
            )
        };
        self.rows(&sql, params)?
            .iter()
            .map(|row| {
                let cells = Cells(row);
                let message = Message::decode(&cells.text(3))?;
                let delta = cells
                    .opt_text(4)
                    .map(|raw| {
                        serde_json::from_str(&raw).map_err(|error| {
                            StoreError::Corrupt(format!("cannot decode changed delta: {error}"))
                        })
                    })
                    .transpose()?;
                Ok(DeltaEntry {
                    seq: cells.int(0),
                    hash: cells.text(1),
                    at: cells.text(2),
                    author: message.actor,
                    operation: message.operation,
                    reason: message.reason,
                    delta,
                })
            })
            .collect()
    }
}

fn issue_snapshot_by_id(
    view: &View<'_>,
    issue_id: i64,
) -> Result<Option<IssueSnapshot>, StoreError> {
    Ok(issue_snapshots_where(view, "id = ?", &[issue_id.into()], Some(issue_id))?.pop())
}

fn issue_snapshots_where(
    view: &View<'_>,
    condition: &str,
    params: &[Value],
    only_issue_id: Option<i64>,
) -> Result<Vec<IssueSnapshot>, StoreError> {
    let last_claim_col = if view.is_v7() {
        "last_claim_branch"
    } else {
        "NULL"
    };
    let sql = format!(
        "SELECT id, project_id, number, title, status, priority, assignee, parent_id, \
         milestone, sort_order, due, claim_holder, claim_branch, claim_worktree, claim_since, \
         {last_claim_col}, revision, updated_at \
         FROM {} WHERE {condition} ORDER BY id",
        view.table("issues")
    );
    let mut snapshots: Vec<IssueSnapshot> = view
        .rows(&sql, params)?
        .iter()
        .map(issue_snapshot_from_row)
        .collect();
    if snapshots.is_empty() {
        return Ok(snapshots);
    }
    let labels_table = view.table("labels");
    let rows = match only_issue_id {
        Some(id) => view.rows(
            &format!(
                "SELECT issue_id, label FROM {labels_table} WHERE issue_id = ? ORDER BY label"
            ),
            &[id.into()],
        )?,
        None => view.rows(
            &format!("SELECT issue_id, label FROM {labels_table} ORDER BY issue_id, label"),
            &[],
        )?,
    };
    let mut by_issue: BTreeMap<i64, Vec<String>> = BTreeMap::new();
    for row in &rows {
        let cells = Cells(row);
        by_issue
            .entry(cells.int(0))
            .or_default()
            .push(cells.text(1));
    }
    for snapshot in &mut snapshots {
        if let Some(labels) = by_issue.remove(&snapshot.issue_id) {
            snapshot.labels = labels;
        }
    }
    Ok(snapshots)
}

fn issue_snapshot_from_row(row: &Row) -> IssueSnapshot {
    let cells = Cells(row);
    let claim = cells.opt_text(11).map(|holder| Claim {
        holder,
        branch: cells.text(12),
        worktree: cells.text(13),
        since: cells.text(14),
    });
    IssueSnapshot {
        issue_id: cells.int(0),
        project_id: cells.int(1),
        number: cells.int(2),
        title: cells.text(3),
        status: cells.text(4),
        priority: cells.int(5),
        assignee: cells.opt_text(6),
        parent_id: cells.opt_int(7),
        labels: Vec::new(),
        milestone: cells.opt_text(8),
        order: cells.real(9),
        due: cells.opt_text(10),
        claim,
        last_claim_branch: cells.opt_text(15),
        revision: cells.int(16),
        updated_at: cells.text(17),
    }
}
