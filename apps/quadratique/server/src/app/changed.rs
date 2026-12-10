use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::Arc;

use acid_cat_core::{Defect, Emitted, EventDefinition, Subscription};
use futures::StreamExt;
use futures::stream::BoxStream;
use serde::Serialize;
use tokio::sync::broadcast::{self, error::RecvError};

use super::board::Board;
use super::model::{self, IssueSummary};
use super::{Context, Refused, emitted};
use crate::catalog::{self, IssueChangedInput};
use crate::domain::{Actor, STACKED_ON};
use crate::store::{
    self, AsOf, BoardSnapshotState, ChangedDelta, Commit, DeltaEntry, IssueRecord, IssueSnapshot,
    View,
};

const MOST_ISSUES: usize = 500;
const MOST_FIELDS: usize = 50;

#[derive(Serialize)]
pub(super) struct Payload {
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

pub(super) fn event() -> EventDefinition<Context> {
    catalog::issue_changed::<Context>()
        .subscribe(|input, subscription| emitted(follow(input, subscription)))
        .untyped()
}

struct Follower {
    context: Arc<Context>,
    input: IssueChangedInput,
    target_issue_id: Option<i64>,
    target_project_id: Option<i64>,
    subscribed_seq: i64,
    commits: broadcast::Receiver<Commit>,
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
        input,
        target_issue_id: None,
        target_project_id: None,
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
        let (state, continuity, pending) = self
            .read_now(move |view| load_initial(view, cursor.as_deref(), subscribed_seq))
            .await?;
        self.set_state(state.seq, state);
        self.continuity = continuity;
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
            match self.commits.recv().await {
                Ok(commit) => {
                    if commit.seq <= self.state_seq {
                        continue;
                    }
                    if commit.seq == self.state_seq + 1
                        && let Some(delta) = commit.delta
                    {
                        let delta = Arc::try_unwrap(delta).unwrap_or_else(|d| (*d).clone());
                        return Ok(Some(DeltaEntry {
                            seq: commit.seq,
                            hash: commit.hash,
                            at: commit.at,
                            author: commit.author,
                            operation: commit.operation,
                            reason: commit.reason,
                            delta: Some(delta),
                        }));
                    }
                    self.continuity = Continuity::AfterGap;
                    if let Some(entry) = self.resync().await? {
                        return Ok(Some(entry));
                    }
                }
                Err(RecvError::Lagged(_)) => self.continuity = Continuity::AfterGap,
                Err(RecvError::Closed) => return Ok(None),
            }
        }
    }

    async fn resync(&mut self) -> Result<Option<DeltaEntry>, Refused> {
        let (snapshot, latest) = self
            .read_now(|view| {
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

        if too_old(self.max_age_ms, &entry.at) {
            self.continuity = Continuity::AfterGap;
            return Ok(None);
        }

        let after_ref = self.state.as_ref().expect("state just stored");
        let payload = self.payload(&entry, delta, &before, after_ref)?;
        let Some(payload) = payload else {
            return Ok(None);
        };
        let emitted = Emitted::new(payload)
            .event_id(&entry.hash)
            .timestamp(&entry.at)
            .cursor(&entry.hash);
        Ok(Some(
            match std::mem::replace(&mut self.continuity, Continuity::Unbroken) {
                Continuity::AfterGap => emitted.truncated(),
                Continuity::Unbroken => emitted,
            },
        ))
    }

    fn payload(
        &self,
        entry: &DeltaEntry,
        delta: &ChangedDelta,
        before: &BoardSnapshotState,
        after: &BoardSnapshotState,
    ) -> Result<Option<Payload>, Refused> {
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
                || change.before.as_ref().map(|p| (&p.workflow, &p.repository))
                    != change.after.as_ref().map(|p| (&p.workflow, &p.repository));
            if affects_issues {
                changed_project_ids.insert(change.project_id);
            }
        }

        let mut candidates: BTreeSet<i64> = fields_by_id.keys().copied().collect();
        for (src, _, tgt) in delta
            .relations_added
            .iter()
            .chain(delta.relations_removed.iter())
        {
            candidates.insert(*src);
            candidates.insert(*tgt);
        }
        if !changed_project_ids.is_empty() {
            for (&issue_id, issue) in after.issues.iter().chain(before.issues.iter()) {
                if changed_project_ids.contains(&issue.project_id) {
                    candidates.insert(issue_id);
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

        let mut summaries: BTreeMap<i64, IssueSummary> = BTreeMap::new();
        if !candidates.is_empty() {
            expand_candidates(before, after, &mut candidates);
            let before_board = board_from_snapshot(before)?;
            let after_board = board_from_snapshot(after)?;
            let caller = &self.context.caller;
            for &id in &candidates {
                let Some(after_rec) = issue_record_from_snapshot(after, id) else {
                    continue;
                };
                let after_summary = after_board.summary(&after_rec, caller)?;
                let before_summary = match issue_record_from_snapshot(before, id) {
                    Some(rec) => Some(before_board.summary(&rec, caller)?),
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
            if !self.wants_issue(id, after.issues.get(&id).map(|i| i.project_id)) {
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

        let projects: Vec<String> = if self.input.issue.is_some() {
            Vec::new()
        } else {
            projects
                .into_iter()
                .filter(|(id, _)| {
                    self.input
                        .project
                        .as_ref()
                        .is_none_or(|_| self.target_project_id == Some(*id))
                })
                .map(|(_, key)| key)
                .collect()
        };

        if issues.is_empty() && projects.is_empty() {
            return Ok(None);
        }
        let cut = (key_changed || issues.len() > MOST_ISSUES).then_some(true);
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

    fn set_state(&mut self, seq: i64, state: BoardSnapshotState) {
        self.resolve_targets(&state);
        self.state_seq = seq;
        self.state = Some(state);
    }

    fn resolve_targets(&mut self, state: &BoardSnapshotState) {
        if self.target_issue_id.is_none()
            && let Some(id) = &self.input.issue
        {
            self.target_issue_id = state.resolve_issue_id(id);
        }
        if self.target_project_id.is_none()
            && let Some(key) = &self.input.project
        {
            self.target_project_id = state.resolve_project_id(key);
        }
    }

    fn wants_issue(&self, issue_id: i64, project_id: Option<i64>) -> bool {
        self.input
            .issue
            .as_ref()
            .is_none_or(|_| self.target_issue_id == Some(issue_id))
            && self
                .input
                .project
                .as_ref()
                .is_none_or(|_| project_id.is_some() && self.target_project_id == project_id)
    }

    async fn read_now<T, F>(&self, work: F) -> Result<T, Refused>
    where
        T: Send + 'static,
        F: for<'c> FnOnce(&View<'c>) -> Result<T, Refused> + Send + 'static,
    {
        self.context.read(AsOf::Now, work).await
    }
}

fn load_initial(
    view: &View<'_>,
    cursor: Option<&str>,
    subscribed_seq: i64,
) -> Result<(BoardSnapshotState, Continuity, Vec<DeltaEntry>), Refused> {
    let snapshot = view.board_snapshot()?;
    let (start_seq, mut continuity) = match cursor {
        None => (subscribed_seq, Continuity::Unbroken),
        Some(cursor) => match view.commit_seq_by_prefix(cursor)? {
            Some(cursor_seq) => (cursor_seq, Continuity::Unbroken),
            None => (subscribed_seq, Continuity::AfterGap),
        },
    };
    let mut entries: Vec<DeltaEntry> = view
        .deltas_after(start_seq)?
        .into_iter()
        .filter(|entry| entry.seq <= snapshot.seq)
        .collect();
    let (base_seq, tail) = match entries.iter().rposition(|entry| entry.delta.is_none()) {
        Some(last_missing) => {
            continuity = Continuity::AfterGap;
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
    Ok((state, continuity, tail))
}

fn too_old(max_age_ms: Option<u64>, at: &str) -> bool {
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::time::Duration;

    use acid_cat_core::{Outcome, Session, SubscribeOptions};
    use jiff::{SignedDuration, Timestamp};
    use serde_json::json;
    use tokio_util::sync::CancellationToken;

    use crate::app::{Context, application};
    use crate::domain::{Caller, WorkingCopy};
    use crate::store::{Author, Call, NewIssue, Store};

    const HUMAN: &str = r#"{"kind":"human","name":"sam"}"#;
    const HANG_GUARD: Duration = Duration::from_secs(60);
    // Far longer than the hang guard: an occurrence that arrives at all is younger than this, however slow the machine.
    const MAX_AGE: SignedDuration = SignedDuration::from_hours(1);

    async fn create_commit(store: &Store, title: &str) -> crate::store::Commit {
        let issue = NewIssue {
            project: "DEM".into(),
            title: title.into(),
            status: "todo".into(),
            created_by: HUMAN.into(),
            ..NewIssue::default()
        };
        let call = Call::new(Author::new(HUMAN).expect("an author"), "issue.create");
        store
            .write(call, move |tx| tx.create_issue(&issue).map(|_| ()))
            .await
            .expect("the write ends")
            .commit
            .expect("commit recorded")
    }

    async fn create(store: &Store, title: &str) {
        let _ = create_commit(store, title).await;
    }

    #[tokio::test]
    async fn a_cursor_whose_commit_delta_is_missing_falls_back_with_truncated() {
        let home = tempfile::tempdir().expect("a temporary directory");
        let store = Store::open(home.path().join("workspace.sqlite")).expect("the store opens");
        let human = Caller {
            actor: serde_json::from_str(HUMAN).expect("an actor"),
            working_copy: WorkingCopy::default(),
        };
        let app = application().expect("the application");
        let session = Session::open(&app, "socket", Arc::new(Context::new(store.clone(), human)));
        let created = session
            .invoke(
                "project.create",
                json!({ "key": "DEM", "name": "Demo" }),
                &CancellationToken::new(),
            )
            .await;
        assert!(matches!(created, Outcome::Value(_)), "{created:?}");

        let first_commit = create_commit(&store, "One").await;
        let second_commit = create_commit(&store, "Two").await;
        store
            .clear_delta_at(second_commit.seq)
            .await
            .expect("clear changed_delta");

        let mut resumed = session
            .subscribe(
                "issue.changed",
                json!({}),
                SubscribeOptions {
                    cursor: Some(first_commit.hash),
                    ..SubscribeOptions::default()
                },
            )
            .expect("the resumed subscription starts");
        create(&store, "AfterGap").await;

        let next_event = tokio::time::timeout(HANG_GUARD, resumed.next())
            .await
            .expect("an occurrence within the hang guard")
            .expect("the subscription goes on")
            .expect("an occurrence");
        assert_eq!(next_event.data["issues"][0]["issue"]["id"], "DEM-3");
        assert!(next_event.truncated, "{next_event:?}");
    }

    #[tokio::test]
    async fn a_live_occurrence_older_than_max_age_is_skipped_and_the_next_one_is_truncated() {
        let home = tempfile::tempdir().expect("a temporary directory");
        let store = Store::open(home.path().join("workspace.sqlite")).expect("the store opens");
        let human = Caller {
            actor: serde_json::from_str(HUMAN).expect("an actor"),
            working_copy: WorkingCopy::default(),
        };
        let app = application().expect("the application");
        let session = Session::open(&app, "socket", Arc::new(Context::new(store.clone(), human)));
        let created = session
            .invoke(
                "project.create",
                json!({ "key": "DEM", "name": "Demo" }),
                &CancellationToken::new(),
            )
            .await;
        assert!(matches!(created, Outcome::Value(_)), "{created:?}");
        let mut live = session
            .subscribe(
                "issue.changed",
                json!({}),
                SubscribeOptions {
                    max_age_ms: Some(MAX_AGE.as_secs_f64() * 1000.0),
                    ..SubscribeOptions::default()
                },
            )
            .expect("the subscription starts");

        store.date_next_commit(Timestamp::now() - MAX_AGE * 2);
        create(&store, "Aged").await;
        create(&store, "Fresh").await;

        let first = tokio::time::timeout(HANG_GUARD, live.next())
            .await
            .expect("an occurrence within the hang guard")
            .expect("the subscription goes on")
            .expect("an occurrence");
        assert_eq!(first.data["issues"][0]["issue"]["title"], "Fresh");
        assert!(first.truncated, "{first:?}");
    }
}
