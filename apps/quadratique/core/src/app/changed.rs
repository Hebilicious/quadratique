use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use acid_cat_core::{Defect, Emitted, EventDefinition, Subscription};
use futures::StreamExt;
use futures::stream::BoxStream;
use serde::Serialize;

use super::board::Board;
use super::model::{self, IssueSummary};
use super::{Context, Refused, emitted};
use crate::catalog::{self, IssueChangedInput};
use crate::domain::{Actor, Caller, STACKED_ON};
use crate::store::{
    self, AsOf, BoardSnapshotState, ChangedDelta, CommitEvent, CommitReceiver, DeltaEntry,
    IssueRecord, IssueSnapshot, View,
};

const MOST_ISSUES: usize = 500;
const MOST_FIELDS: usize = 50;

#[derive(Serialize)]
pub struct Payload {
    commit: String,
    at: String,
    author: Actor,
    operation: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    reason: Option<String>,
    issues: Vec<ChangedIssue>,
    projects: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    cut: Option<bool>,
}

#[derive(Serialize)]
struct ChangedIssue {
    issue: IssueSummary,
    fields: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChangedFilter {
    pub issue: Option<String>,
    pub project: Option<String>,
    pub target_issue_id: Option<i64>,
    pub target_project_id: Option<i64>,
}

impl ChangedFilter {
    pub fn resolve_targets(&mut self, state: &BoardSnapshotState) -> bool {
        let mut changed = false;
        if self.target_issue_id.is_none()
            && let Some(id) = &self.issue
        {
            self.target_issue_id = state.resolve_issue_id(id);
            changed |= self.target_issue_id.is_some();
        }
        if self.target_project_id.is_none()
            && let Some(key) = &self.project
        {
            self.target_project_id = state.resolve_project_id(key);
            changed |= self.target_project_id.is_some();
        }
        changed
    }

    pub fn wants_issue(&self, issue_id: i64, project_id: Option<i64>) -> bool {
        self.issue
            .as_ref()
            .is_none_or(|_| self.target_issue_id == Some(issue_id))
            && self
                .project
                .as_ref()
                .is_none_or(|_| project_id.is_some() && self.target_project_id == project_id)
    }
}

pub struct PreparedDelta {
    fields_by_id: BTreeMap<i64, BTreeSet<String>>,
    projects: BTreeSet<(i64, String)>,
    key_changed: bool,
    candidates: BTreeMap<i64, (Option<IssueRecord>, IssueRecord)>,
    before_board: Option<Board>,
    after_board: Option<Board>,
}

pub fn prepare_changed_delta(
    delta: &ChangedDelta,
    before: &BoardSnapshotState,
    after: &BoardSnapshotState,
) -> Result<PreparedDelta, Refused> {
    let mut fields_by_id: BTreeMap<i64, BTreeSet<String>> = BTreeMap::new();
    for change in &delta.issues {
        fields_by_id
            .entry(change.issue_id)
            .or_default()
            .extend(change.fields.iter().cloned());
    }

    let mut projects: BTreeSet<(i64, String)> = BTreeSet::new();
    let mut key_changed = false;
    let mut changed_project_ids: BTreeSet<i64> = BTreeSet::new();
    for change in &delta.projects {
        if change.key_changed {
            key_changed = true;
        }
        if let Some(key) = change
            .after
            .as_ref()
            .or(change.before.as_ref())
            .map(|project| project.key.clone())
        {
            projects.insert((change.project_id, key));
        }
        let affects_issues = change.key_changed
            || change
                .before
                .as_ref()
                .map(|p| (&p.workflow, &p.repository, &p.remote))
                != change
                    .after
                    .as_ref()
                    .map(|p| (&p.workflow, &p.repository, &p.remote));
        if affects_issues {
            changed_project_ids.insert(change.project_id);
        }
    }

    let mut candidate_ids: BTreeSet<i64> = fields_by_id.keys().copied().collect();
    for (src, _, tgt) in delta
        .relations_added
        .iter()
        .chain(delta.relations_removed.iter())
    {
        candidate_ids.insert(*src);
        candidate_ids.insert(*tgt);
    }
    if !changed_project_ids.is_empty() {
        for (&issue_id, issue) in after.issues.iter().chain(before.issues.iter()) {
            if changed_project_ids.contains(&issue.project_id) {
                candidate_ids.insert(issue_id);
                if delta
                    .projects
                    .iter()
                    .any(|pd| pd.project_id == issue.project_id && pd.key_changed)
                {
                    fields_by_id
                        .entry(issue_id)
                        .or_default()
                        .insert("project".into());
                }
            }
        }
    }

    let mut candidates = BTreeMap::new();
    let (before_board, after_board) = if !candidate_ids.is_empty() {
        expand_candidates(before, after, &mut candidate_ids);
        let before_board = board_from_snapshot(before)?;
        let after_board = board_from_snapshot(after)?;
        for id in candidate_ids {
            if let Some(after_rec) = issue_record_from_snapshot(after, id) {
                let before_rec = issue_record_from_snapshot(before, id);
                candidates.insert(id, (before_rec, after_rec));
            }
        }
        (Some(before_board), Some(after_board))
    } else {
        (None, None)
    };

    Ok(PreparedDelta {
        fields_by_id,
        projects,
        key_changed,
        candidates,
        before_board,
        after_board,
    })
}

pub fn project_changed_payload(
    prepared: &PreparedDelta,
    entry: &DeltaEntry,
    after: &BoardSnapshotState,
    caller: &Caller,
    filter: &ChangedFilter,
) -> Result<Option<Payload>, Refused> {
    let mut fields_by_id = prepared.fields_by_id.clone();
    let mut summaries: BTreeMap<i64, IssueSummary> = BTreeMap::new();
    if let (Some(before_board), Some(after_board)) = (&prepared.before_board, &prepared.after_board)
    {
        for (&id, (before_rec, after_rec)) in &prepared.candidates {
            let after_summary = after_board.summary(after_rec, caller)?;
            let before_summary = match before_rec {
                Some(rec) => Some(before_board.summary(rec, caller)?),
                None => None,
            };
            let computed = [
                (
                    "category",
                    before_summary
                        .as_ref()
                        .is_none_or(|was| was.category != after_summary.category),
                ),
                (
                    "ready",
                    before_summary
                        .as_ref()
                        .is_none_or(|was| was.ready != after_summary.ready),
                ),
                (
                    "blockedBy",
                    before_summary
                        .as_ref()
                        .is_none_or(|was| was.blocked_by != after_summary.blocked_by),
                ),
                (
                    "notReady",
                    before_summary
                        .as_ref()
                        .is_none_or(|was| was.not_ready != after_summary.not_ready),
                ),
            ];
            for (field, changed) in computed {
                if changed {
                    fields_by_id.entry(id).or_default().insert(field.into());
                }
            }
            summaries.insert(id, after_summary);
        }
    }

    let mut issues: Vec<(String, ChangedIssue)> = Vec::new();
    for (id, names) in fields_by_id {
        if !filter.wants_issue(id, after.issues.get(&id).map(|i| i.project_id)) {
            continue;
        }
        let Some(summary) = summaries.remove(&id) else {
            continue;
        };
        issues.push((
            summary.id.clone(),
            ChangedIssue {
                issue: summary,
                fields: names.into_iter().take(MOST_FIELDS).collect(),
            },
        ));
    }
    issues.sort_by(|left, right| left.0.cmp(&right.0));
    let mut issues: Vec<ChangedIssue> = issues.into_iter().map(|(_, item)| item).collect();

    let projects: Vec<String> = if filter.issue.is_some() {
        Vec::new()
    } else {
        prepared
            .projects
            .iter()
            .filter(|(id, _)| {
                filter
                    .project
                    .as_ref()
                    .is_none_or(|_| filter.target_project_id == Some(*id))
            })
            .map(|(_, key)| key.clone())
            .collect()
    };

    if issues.is_empty() && projects.is_empty() {
        return Ok(None);
    }
    let cut = (prepared.key_changed || issues.len() > MOST_ISSUES).then_some(true);
    issues.truncate(MOST_ISSUES);
    Ok(Some(Payload {
        commit: entry.hash.clone(),
        at: entry.at.clone(),
        author: model::actor(&entry.author)?,
        operation: entry.operation.clone(),
        reason: entry.reason.clone(),
        issues,
        projects,
        cut,
    }))
}

pub fn project_filtered_changed(
    prepared: &PreparedDelta,
    entry: &DeltaEntry,
    after: &BoardSnapshotState,
    caller: &Caller,
    filter: &mut ChangedFilter,
    max_age_ms: Option<u64>,
    after_gap: &mut bool,
) -> Result<Option<Emitted<Payload>>, Refused> {
    if is_too_old(max_age_ms, &entry.at) {
        *after_gap = true;
        return Ok(None);
    }
    filter.resolve_targets(after);
    let Some(payload) = project_changed_payload(prepared, entry, after, caller, filter)? else {
        return Ok(None);
    };
    let truncated = std::mem::take(after_gap);
    Ok(Some(emit_changed(entry, payload, truncated)))
}

pub fn emit_changed(entry: &DeltaEntry, payload: Payload, truncated: bool) -> Emitted<Payload> {
    let emitted = Emitted::new(payload)
        .event_id(&entry.hash)
        .timestamp(&entry.at)
        .cursor(&entry.hash);
    if truncated {
        emitted.truncated()
    } else {
        emitted
    }
}

pub(super) fn event() -> EventDefinition<Context> {
    catalog::issue_changed::<Context>()
        .subscribe(|input, subscription| emitted(follow(input, subscription)))
        .untyped()
}

struct Follower {
    context: Arc<Context>,
    filter: ChangedFilter,
    subscribed_seq: i64,
    commits: CommitReceiver,
    max_age_ms: Option<u64>,
    phase: Phase,
    continuity: Continuity,
    state_seq: i64,
    state: Option<BoardSnapshotState>,
}

enum Phase {
    Initial { cursor: Option<String> },
    Replaying { pending: VecDeque<DeltaEntry> },
    Live,
}

enum Continuity {
    Unbroken,
    AfterGap,
}

fn follow(
    input: IssueChangedInput,
    subscription: Subscription<Context>,
) -> BoxStream<'static, Result<Emitted<Payload>, Defect>> {
    let context = subscription.context_arc();
    let (subscribed_seq, commits) = match context.store() {
        Ok(store) => store.subscribe_at(),
        Err(refused) => {
            return futures::stream::once(async move { Err(Defect::new(format!("{refused:?}"))) })
                .boxed();
        }
    };
    let follower = Follower {
        subscribed_seq,
        commits,
        context,
        filter: ChangedFilter {
            issue: input.issue,
            project: input.project,
            target_issue_id: None,
            target_project_id: None,
        },
        max_age_ms: subscription.max_age_ms(),
        phase: Phase::Initial {
            cursor: subscription.cursor().map(str::to_owned),
        },
        continuity: Continuity::Unbroken,
        state_seq: 0,
        state: None,
    };
    futures::stream::unfold(follower, |mut follower| async move {
        match follower.next().await {
            Ok(Some(emitted)) => Some((Ok(emitted), follower)),
            Ok(None) => None,
            Err(refused) => Some((Err(Defect::new(format!("{refused:?}"))), follower)),
        }
    })
    .boxed()
}

impl Follower {
    async fn next(&mut self) -> Result<Option<Emitted<Payload>>, Refused> {
        loop {
            let entry = match &mut self.phase {
                Phase::Initial { cursor } => {
                    let cursor = cursor.take();
                    self.phase = self.resume(cursor).await?;
                    continue;
                }
                Phase::Replaying { pending } => match pending.pop_front() {
                    Some(entry) => entry,
                    None => {
                        self.phase = Phase::Live;
                        continue;
                    }
                },
                Phase::Live => match self.receive().await? {
                    Some(entry) => entry,
                    None => return Ok(None),
                },
            };
            if let Some(emitted) = self.deliver(entry)? {
                return Ok(Some(emitted));
            }
        }
    }

    async fn resume(&mut self, cursor: Option<String>) -> Result<Phase, Refused> {
        let subscribed_seq = self.subscribed_seq;
        let (state, after_gap, pending) = self
            .context
            .read(AsOf::Now, move |view| {
                load_initial_deltas(view, cursor.as_deref(), subscribed_seq)
            })
            .await?;
        self.set_state(state.seq, state);
        self.continuity = if after_gap {
            Continuity::AfterGap
        } else {
            Continuity::Unbroken
        };
        if pending.is_empty() {
            Ok(Phase::Live)
        } else {
            Ok(Phase::Replaying {
                pending: pending.into(),
            })
        }
    }

    async fn receive(&mut self) -> Result<Option<DeltaEntry>, Refused> {
        loop {
            match super::next_commit_or_revoked(&mut self.commits, self.context.revocation()).await
            {
                Some(CommitEvent::Commit(commit)) => {
                    let commit = *commit;
                    if commit.seq <= self.state_seq {
                        continue;
                    }
                    if commit.seq == self.state_seq + 1 && commit.delta.is_some() {
                        return Ok(Some(DeltaEntry::from_commit(commit)));
                    }
                    self.continuity = Continuity::AfterGap;
                    if let Some(entry) = self.resync().await? {
                        return Ok(Some(entry));
                    }
                }
                Some(CommitEvent::Lagged(_)) => self.continuity = Continuity::AfterGap,
                None => return Ok(None),
            }
        }
    }

    async fn resync(&mut self) -> Result<Option<DeltaEntry>, Refused> {
        let (snapshot, latest) = self
            .context
            .read(AsOf::Now, |view| {
                let snapshot = view.board_snapshot()?;
                let latest = if snapshot.seq > 0 {
                    view.delta_at(snapshot.seq)?
                } else {
                    None
                };
                Ok((snapshot, latest))
            })
            .await?;
        if let Some(entry) = latest
            && entry.seq == snapshot.seq
            && let Some(delta) = &entry.delta
        {
            let mut before = snapshot;
            before.apply_backward(delta);
            self.set_state(entry.seq - 1, before);
            return Ok(Some(entry));
        }
        self.set_state(snapshot.seq, snapshot);
        Ok(None)
    }

    fn deliver(&mut self, entry: DeltaEntry) -> Result<Option<Emitted<Payload>>, Refused> {
        let Some(delta) = entry.delta.as_ref() else {
            self.continuity = Continuity::AfterGap;
            return Ok(None);
        };
        let before = self
            .state
            .take()
            .ok_or_else(|| Refused::defect("subscriber state absent before delta"))?;
        let mut after = before.clone();
        after.apply_forward(delta);
        self.set_state(entry.seq, after);

        let after_ref = self.state.as_ref().expect("state just stored");
        let prepared = prepare_changed_delta(delta, &before, after_ref)?;
        let mut after_gap = matches!(self.continuity, Continuity::AfterGap);
        let result = project_filtered_changed(
            &prepared,
            &entry,
            after_ref,
            &self.context.caller,
            &mut self.filter,
            self.max_age_ms,
            &mut after_gap,
        )?;
        self.continuity = if after_gap {
            Continuity::AfterGap
        } else {
            Continuity::Unbroken
        };
        Ok(result)
    }

    fn set_state(&mut self, seq: i64, state: BoardSnapshotState) {
        self.filter.resolve_targets(&state);
        self.state_seq = seq;
        self.state = Some(state);
    }
}

pub fn load_initial_deltas(
    view: &View<'_>,
    cursor: Option<&str>,
    subscribed_seq: i64,
) -> Result<(BoardSnapshotState, bool, Vec<DeltaEntry>), Refused> {
    let snapshot = view.board_snapshot()?;
    let (start_seq, mut after_gap) = match cursor {
        None => (subscribed_seq, false),
        Some(cursor) => match view.commit_seq_by_prefix(cursor)? {
            Some(cursor_seq) => (cursor_seq, false),
            None => (subscribed_seq, true),
        },
    };
    let mut entries: Vec<DeltaEntry> = view
        .deltas_after(start_seq)?
        .into_iter()
        .filter(|entry| entry.seq <= snapshot.seq)
        .collect();
    let (base_seq, tail) = match entries.iter().rposition(|entry| entry.delta.is_none()) {
        Some(last_missing) => {
            after_gap = true;
            let after_missing = &entries[last_missing + 1..];
            let post_sub = after_missing
                .iter()
                .position(|entry| entry.seq > subscribed_seq)
                .unwrap_or(after_missing.len());
            let tail_start = last_missing + 1 + post_sub;
            let tail = entries.split_off(tail_start);
            let base = if tail.is_empty() {
                snapshot.seq
            } else {
                entries[tail_start - 1].seq
            };
            (base, tail)
        }
        None => (start_seq, entries),
    };
    let mut state = snapshot;
    for entry in tail.iter().rev() {
        if let Some(delta) = &entry.delta {
            state.apply_backward(delta);
        }
    }
    state.seq = base_seq;
    Ok((state, after_gap, tail))
}

pub fn is_too_old(max_age_ms: Option<u64>, at: &str) -> bool {
    let Some(max_age_ms) = max_age_ms else {
        return false;
    };
    let age = jiff::SignedDuration::from_millis(i64::try_from(max_age_ms).unwrap_or(i64::MAX));
    let oldest = jiff::Timestamp::now()
        .checked_sub(age)
        .unwrap_or(jiff::Timestamp::MIN);
    at < oldest
        .strftime("%Y-%m-%dT%H:%M:%S%.3fZ")
        .to_string()
        .as_str()
}

struct Adjacency {
    parents: BTreeMap<i64, i64>,
    children: BTreeMap<i64, Vec<i64>>,
    blocks_out: BTreeMap<i64, Vec<i64>>,
    stacked_in: BTreeMap<i64, Vec<i64>>,
}

impl Adjacency {
    fn of(state: &BoardSnapshotState) -> Adjacency {
        let mut parents = BTreeMap::new();
        let mut children: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
        for (&id, issue) in &state.issues {
            if let Some(parent_id) = issue.parent_id {
                parents.insert(id, parent_id);
                children.entry(parent_id).or_default().push(id);
            }
        }
        let mut blocks_out: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
        let mut stacked_in: BTreeMap<i64, Vec<i64>> = BTreeMap::new();
        for (src, kind, tgt) in &state.relations {
            match kind.as_str() {
                "blocks" => blocks_out.entry(*src).or_default().push(*tgt),
                kind if kind == STACKED_ON => stacked_in.entry(*tgt).or_default().push(*src),
                _ => {}
            }
        }
        Adjacency {
            parents,
            children,
            blocks_out,
            stacked_in,
        }
    }

    fn push_neighbors(&self, id: i64, candidates: &mut BTreeSet<i64>, queue: &mut VecDeque<i64>) {
        if let Some(&parent) = self.parents.get(&id)
            && candidates.insert(parent)
        {
            queue.push_back(parent);
        }
        for group in [&self.children, &self.blocks_out, &self.stacked_in] {
            if let Some(list) = group.get(&id) {
                for &next in list {
                    if candidates.insert(next) {
                        queue.push_back(next);
                    }
                }
            }
        }
    }
}

fn expand_candidates(
    before: &BoardSnapshotState,
    after: &BoardSnapshotState,
    candidates: &mut BTreeSet<i64>,
) {
    let before_adj = Adjacency::of(before);
    let after_adj = Adjacency::of(after);
    let mut queue: VecDeque<i64> = candidates.iter().copied().collect();
    while let Some(id) = queue.pop_front() {
        before_adj.push_neighbors(id, candidates, &mut queue);
        after_adj.push_neighbors(id, candidates, &mut queue);
    }
}

fn issue_display_id(state: &BoardSnapshotState, issue_id: i64) -> Option<String> {
    let issue = state.issues.get(&issue_id)?;
    let project = state.projects.get(&issue.project_id)?;
    Some(format!("{}-{}", project.key, issue.number))
}

fn snapshot_meta<'a>(
    state: &'a BoardSnapshotState,
    snapshot: &IssueSnapshot,
) -> Option<(&'a store::Project, String, Option<String>, Option<String>)> {
    let project = state.projects.get(&snapshot.project_id)?;
    let parent = snapshot
        .parent_id
        .and_then(|pid| issue_display_id(state, pid));
    let category = project
        .workflow
        .statuses
        .iter()
        .find(|status| status.key == snapshot.status)
        .map(|status| status.category.clone());
    Some((
        project,
        format!("{}-{}", project.key, snapshot.number),
        parent,
        category,
    ))
}

fn board_from_snapshot(state: &BoardSnapshotState) -> Result<Board, Refused> {
    let mut issues = Vec::with_capacity(state.issues.len());
    for snapshot in state.issues.values() {
        let Some((project, id, parent, category)) = snapshot_meta(state, snapshot) else {
            continue;
        };
        issues.push(store::WaitNode {
            id,
            parent,
            status: snapshot.status.clone(),
            category,
            project: project.key.clone(),
            claim_branch: snapshot.claim.as_ref().map(|claim| claim.branch.clone()),
            last_claim_branch: snapshot.last_claim_branch.clone(),
        });
    }
    let mut links = Vec::with_capacity(state.relations.len());
    for (src, kind, tgt) in &state.relations {
        if let (Some(source), Some(target)) =
            (issue_display_id(state, *src), issue_display_id(state, *tgt))
        {
            links.push(store::Link {
                source,
                kind: kind.clone(),
                target,
            });
        }
    }
    Board::from_graph(&store::Graph { issues, links }, state.projects.values())
}

fn issue_record_from_snapshot(state: &BoardSnapshotState, issue_id: i64) -> Option<IssueRecord> {
    let snapshot = state.issues.get(&issue_id)?;
    let (project, id, parent, category) = snapshot_meta(state, snapshot)?;
    Some(IssueRecord {
        row_id: snapshot.issue_id,
        project_id: snapshot.project_id,
        id,
        project: project.key.clone(),
        number: snapshot.number,
        title: snapshot.title.clone(),
        status: snapshot.status.clone(),
        category,
        priority: snapshot.priority,
        labels: snapshot.labels.clone(),
        assignee: snapshot.assignee.clone(),
        parent,
        milestone: snapshot.milestone.clone(),
        order: snapshot.order,
        due: snapshot.due.clone(),
        description: None,
        acceptance: None,
        evidence: None,
        claim: snapshot.claim.clone(),
        revision: snapshot.revision,
        created_by: String::new(),
        created_at: String::new(),
        updated_at: snapshot.updated_at.clone(),
    })
}
