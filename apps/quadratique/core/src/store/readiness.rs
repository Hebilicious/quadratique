use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use super::backend::{Cells, SqlBackend, read_head_seq};
use super::bundle::{
    IssuePatch, Patch, ProjectPatch, ProjectRow, SlimIssue, WorkflowStatus, read_relations,
};
use super::error::StoreError;
use super::snapshot::BoardSnapshot;
use super::types::{Graph, IssueColumn, Link, WaitNode};

#[derive(Debug, Clone)]
struct CachedProject {
    key: String,
    categories: BTreeMap<String, String>,
}

impl CachedProject {
    fn from_row(row: &ProjectRow) -> Self {
        Self::from_parts(row.key.clone(), &row.statuses)
    }

    fn from_parts(key: String, statuses: &[WorkflowStatus]) -> Self {
        Self {
            key,
            categories: statuses
                .iter()
                .map(|s| (s.key.clone(), s.category.clone()))
                .collect(),
        }
    }
}

#[derive(Debug, Clone)]
struct CachedIssue {
    project_id: i64,
    number: i64,
    parent_id: Option<i64>,
    status: String,
    sort_order: f64,
    has_claim: bool,
    is_human_assignee: bool,
    claim_branch: Option<String>,
    last_claim_branch: Option<String>,
}

fn is_human_assignee(raw: Option<&str>) -> bool {
    raw.and_then(|raw| serde_json::from_str::<serde_json::Value>(raw).ok())
        .is_some_and(|value| value.get("kind").and_then(|kind| kind.as_str()) == Some("human"))
}

fn norm_order(value: f64) -> f64 {
    if value == 0.0 { 0.0 } else { value }
}

impl CachedIssue {
    fn from_slim(issue: &SlimIssue) -> Self {
        Self {
            project_id: issue.project_id,
            number: issue.number,
            parent_id: issue.parent_id,
            status: issue.status.clone(),
            sort_order: issue.sort_order,
            has_claim: issue.claim.is_some(),
            is_human_assignee: is_human_assignee(issue.assignee.as_deref()),
            claim_branch: issue.claim.as_ref().map(|c| c.branch.clone()),
            last_claim_branch: issue.last_claim_branch.clone(),
        }
    }
}

pub(crate) enum GraphPredicate {
    Project(i64),
    Column {
        column: IssueColumn,
        none_of: bool,
        ints: Vec<i64>,
        strs: Vec<String>,
    },
    ClaimAny,
    ClaimUnclaimed,
    AssigneeAnyHuman,
}

#[derive(Debug, Clone)]
pub struct ReadinessGraph {
    seq: i64,
    projects: BTreeMap<i64, CachedProject>,
    issues: BTreeMap<i64, CachedIssue>,
    relations: BTreeSet<(i64, String, i64)>,
}

impl ReadinessGraph {
    pub(crate) fn seq(&self) -> i64 {
        self.seq
    }

    pub fn hydrate(backend: &dyn SqlBackend) -> Result<Self, StoreError> {
        let seq = read_head_seq(backend)?;
        let mut projects = BTreeMap::new();
        for row in backend.query("SELECT id, key FROM projects ORDER BY id", &[])? {
            let cells = Cells(&row);
            projects.insert(
                cells.int(0),
                CachedProject {
                    key: cells.text(1),
                    categories: BTreeMap::new(),
                },
            );
        }
        for row in backend.query("SELECT project_id, key, category FROM statuses", &[])? {
            let cells = Cells(&row);
            if let Some(project) = projects.get_mut(&cells.int(0)) {
                project.categories.insert(cells.text(1), cells.text(2));
            }
        }
        let mut issues = BTreeMap::new();
        for row in backend.query(
            "SELECT id, project_id, number, parent_id, status, sort_order, claim_holder IS NOT NULL, assignee, claim_branch, last_claim_branch \
             FROM issues ORDER BY id",
            &[],
        )? {
            let cells = Cells(&row);
            issues.insert(
                cells.int(0),
                CachedIssue {
                    project_id: cells.int(1),
                    number: cells.int(2),
                    parent_id: cells.opt_int(3),
                    status: cells.text(4),
                    sort_order: cells.real(5),
                    has_claim: cells.int(6) != 0,
                    is_human_assignee: is_human_assignee(cells.opt_text(7).as_deref()),
                    claim_branch: cells.opt_text(8),
                    last_claim_branch: cells.opt_text(9),
                },
            );
        }
        let relations = read_relations(backend, "relations")?
            .into_iter()
            .map(|rel| (rel.source_id, rel.kind, rel.target_id))
            .collect();
        Ok(Self {
            seq,
            projects,
            issues,
            relations,
        })
    }

    pub(crate) fn from_snapshot(snapshot: &BoardSnapshot) -> Self {
        let projects = snapshot
            .projects
            .iter()
            .map(|(&id, row)| (id, CachedProject::from_row(row)))
            .collect();
        let issues = snapshot
            .issues
            .iter()
            .map(|(&id, row)| (id, CachedIssue::from_slim(row)))
            .collect();
        let relations = snapshot
            .relations
            .iter()
            .map(|rel| (rel.source_id, rel.kind.clone(), rel.target_id))
            .collect();
        Self {
            seq: snapshot.seq,
            projects,
            issues,
            relations,
        }
    }

    pub(crate) fn apply_patch(&mut self, seq: i64, patch: &Patch) -> Result<(), StoreError> {
        for change in &patch.projects {
            match change {
                ProjectPatch::Create { project } => {
                    self.projects
                        .insert(project.id, CachedProject::from_row(project));
                }
                ProjectPatch::Delete { project } => {
                    self.projects.remove(&project.id);
                }
                ProjectPatch::Update { id, fields } => {
                    let cached = self.projects.get_mut(id).ok_or_else(|| {
                        StoreError::Corrupt(format!("missing project {id} in readiness cache"))
                    })?;
                    if let Some(key) = &fields.key {
                        cached.key = key.after.clone();
                    }
                    if let Some(statuses) = &fields.statuses {
                        cached.categories = statuses
                            .after
                            .iter()
                            .map(|s| (s.key.clone(), s.category.clone()))
                            .collect();
                    }
                }
            }
        }
        for change in &patch.issues {
            match change {
                IssuePatch::Create { issue } => {
                    self.issues
                        .insert(issue.slim.id, CachedIssue::from_slim(&issue.slim));
                }
                IssuePatch::Delete { issue } => {
                    self.issues.remove(&issue.slim.id);
                }
                IssuePatch::Update { id, fields } => {
                    let cached = self.issues.get_mut(id).ok_or_else(|| {
                        StoreError::Corrupt(format!("missing issue {id} in readiness cache"))
                    })?;
                    if let Some(project_id) = &fields.project_id {
                        cached.project_id = project_id.after;
                    }
                    if let Some(number) = &fields.number {
                        cached.number = number.after;
                    }
                    if let Some(parent_id) = &fields.parent_id {
                        cached.parent_id = parent_id.after;
                    }
                    if let Some(status) = &fields.status {
                        cached.status = status.after.clone();
                    }
                    if let Some(sort_order) = &fields.sort_order {
                        cached.sort_order = sort_order.after;
                    }
                    if let Some(assignee) = &fields.assignee {
                        cached.is_human_assignee = is_human_assignee(assignee.after.as_deref());
                    }
                    if let Some(claim) = &fields.claim {
                        cached.has_claim = claim.after.is_some();
                        cached.claim_branch = claim.after.as_ref().map(|c| c.branch.clone());
                    }
                    if let Some(last_claim_branch) = &fields.last_claim_branch {
                        cached.last_claim_branch = last_claim_branch.after.clone();
                    }
                }
            }
        }
        for rel in &patch.relations_removed {
            self.relations
                .remove(&(rel.source_id, rel.kind.clone(), rel.target_id));
        }
        for rel in &patch.relations_added {
            self.relations
                .insert((rel.source_id, rel.kind.clone(), rel.target_id));
        }
        self.seq = seq;
        Ok(())
    }

    pub(crate) fn has_relation_kind(&self, kind: &str) -> bool {
        self.relations.iter().any(|(_, k, _)| k == kind)
    }

    pub(crate) fn matching_issue_ids(
        &self,
        predicates: &[GraphPredicate],
        cursor: Option<(f64, &str, i64)>,
    ) -> Vec<i64> {
        let mut matched: Vec<(f64, &str, i64, i64)> = Vec::new();
        for (&issue_id, issue) in &self.issues {
            let Some(project) = self.projects.get(&issue.project_id) else {
                continue;
            };
            if !predicates
                .iter()
                .all(|pred| pred.matches(issue_id, issue, project))
            {
                continue;
            }
            let order = norm_order(issue.sort_order);
            if let Some((c_order, c_proj, c_num)) = cursor {
                let cmp = order
                    .total_cmp(&norm_order(c_order))
                    .then_with(|| project.key.as_str().cmp(c_proj))
                    .then_with(|| issue.number.cmp(&c_num));
                if !cmp.is_gt() {
                    continue;
                }
            }
            matched.push((order, project.key.as_str(), issue.number, issue_id));
        }
        matched.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.cmp(b.1))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| Ordering::Equal)
        });
        matched.into_iter().map(|(_, _, _, id)| id).collect()
    }

    pub fn to_graph(&self) -> Graph {
        let display_id = |issue_id: i64| -> Option<String> {
            let issue = self.issues.get(&issue_id)?;
            let project = self.projects.get(&issue.project_id)?;
            Some(format!("{}-{}", project.key, issue.number))
        };
        let mut issues = Vec::with_capacity(self.issues.len());
        for issue in self.issues.values() {
            let Some(project) = self.projects.get(&issue.project_id) else {
                continue;
            };
            let parent = issue.parent_id.and_then(display_id);
            let category = project.categories.get(&issue.status).cloned();
            issues.push(WaitNode {
                id: format!("{}-{}", project.key, issue.number),
                parent,
                status: issue.status.clone(),
                category,
                project: project.key.clone(),
                claim_branch: issue.claim_branch.clone(),
                last_claim_branch: issue.last_claim_branch.clone(),
            });
        }
        let mut links = Vec::with_capacity(self.relations.len());
        for (src, kind, tgt) in &self.relations {
            if let (Some(source), Some(target)) = (display_id(*src), display_id(*tgt)) {
                links.push(Link {
                    source,
                    kind: kind.clone(),
                    target,
                });
            }
        }
        links.sort_by(|a, b| (&a.source, &a.kind, &a.target).cmp(&(&b.source, &b.kind, &b.target)));
        Graph { issues, links }
    }
}

impl GraphPredicate {
    fn matches(&self, issue_id: i64, issue: &CachedIssue, project: &CachedProject) -> bool {
        match self {
            GraphPredicate::Project(project_id) => issue.project_id == *project_id,
            GraphPredicate::Column {
                column,
                none_of,
                ints,
                strs,
            } => {
                let matched = match column {
                    IssueColumn::Id => ints.contains(&issue_id),
                    IssueColumn::Project => ints.contains(&issue.project_id),
                    IssueColumn::Parent => match issue.parent_id {
                        Some(parent_id) => ints.contains(&parent_id),
                        None => return *none_of,
                    },
                    IssueColumn::Status => strs.iter().any(|v| v == &issue.status),
                    IssueColumn::Category => match project.categories.get(&issue.status) {
                        Some(cat) => strs.iter().any(|v| v == cat),
                        None => return *none_of,
                    },
                    _ => false,
                };
                if *none_of { !matched } else { matched }
            }
            GraphPredicate::ClaimAny => issue.has_claim,
            GraphPredicate::ClaimUnclaimed => !issue.has_claim,
            GraphPredicate::AssigneeAnyHuman => issue.is_human_assignee,
        }
    }
}
