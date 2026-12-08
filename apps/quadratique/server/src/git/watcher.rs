use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{broadcast, mpsc, oneshot};
use tokio::task::JoinHandle;
use tokio::time::{Instant, Interval, MissedTickBehavior};

use super::checks::{Check, Checks, ChecksError, Verdict};
use super::remote;
use super::repository::{GitError, LandingTips, Repository, landing_tips};
use super::watch::{Landed, Observed, continues, step};
use crate::app::checks;
use crate::app::landings::{self, Watched};
use crate::store::{ClaimedWork, Store};

pub const EVERY: Duration = Duration::from_secs(2);
pub const READ_WAIT: Duration = EVERY;
pub const CHECKS_EVERY: Duration = Duration::from_secs(30);
const MAX_BACKOFF_FACTOR: u32 = 120;
const MOVES_OF_A_HOLDER: [&str; 4] = [
    "issue.claim",
    "issue.finish",
    "issue.release",
    "issue.update",
];

enum Request {
    Look(Scope, Waiter),
    Stop,
}

enum Waiter {
    Done(oneshot::Sender<()>),
    Confirm(String, oneshot::Sender<Result<Confirmed, LookFailed>>),
}

impl Waiter {
    fn answer(self, report: &Report) {
        match self {
            Waiter::Done(done) => {
                let _ = done.send(());
            }
            Waiter::Confirm(key, done) => {
                let outcome = report.get(&key).cloned().unwrap_or_else(|| {
                    Err(LookFailed::Failed(format!(
                        "the ref watcher did not look at the project {key}: it has no repository, or the projects could not be read"
                    )))
                });
                let _ = done.send(outcome);
            }
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Confirmed {
    pub repository: String,
    pub default_branch: String,
    pub tips: LandingTips,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum LookFailed {
    #[error("{0}")]
    TimedOut(String),
    #[error("{0}")]
    Failed(String),
}

impl From<GitError> for LookFailed {
    fn from(error: GitError) -> LookFailed {
        match error {
            GitError::TooSlow { .. } => LookFailed::TimedOut(error.to_string()),
            other => LookFailed::Failed(other.to_string()),
        }
    }
}

type Report = BTreeMap<String, Result<Confirmed, LookFailed>>;

enum Scope {
    Every,
    Projects(BTreeSet<String>),
}

impl Scope {
    fn widen(self, other: Scope) -> Scope {
        match (self, other) {
            (Scope::Projects(mut keys), Scope::Projects(more)) => {
                keys.extend(more);
                Scope::Projects(keys)
            }
            _ => Scope::Every,
        }
    }

    fn covers(&self, key: &str) -> bool {
        match self {
            Scope::Every => true,
            Scope::Projects(keys) => keys.contains(key),
        }
    }
}

struct Looking {
    scope: Scope,
    waiting: Vec<Waiter>,
}

impl Looking {
    fn of(scope: Scope, done: Option<Waiter>) -> Looking {
        Looking {
            scope,
            waiting: done.into_iter().collect(),
        }
    }

    fn join(self, scope: Scope, done: Waiter) -> Looking {
        let mut waiting = self.waiting;
        waiting.push(done);
        Looking {
            scope: self.scope.widen(scope),
            waiting,
        }
    }
}

enum Phase {
    Idle,
    Observing(Looking),
    Stopping,
}

pub struct Watcher {
    looks: Looks,
    task: JoinHandle<()>,
}

#[derive(Clone)]
pub struct Looks {
    requests: mpsc::UnboundedSender<Request>,
    wait: Duration,
}

impl Looks {
    pub async fn project(&self, key: &str) {
        let (done, looked) = oneshot::channel();
        if self.ask(one(key), Waiter::Done(done)) {
            let _ = tokio::time::timeout(self.wait, looked).await;
        }
    }

    pub fn confirm(
        &self,
        key: &str,
    ) -> impl Future<Output = Result<Confirmed, LookFailed>> + use<> {
        let (done, looked) = oneshot::channel();
        let asked = self.ask(one(key), Waiter::Confirm(key.to_owned(), done));
        async move {
            let stopped = || LookFailed::Failed("the ref watcher stopped before it looked".into());
            if !asked {
                return Err(stopped());
            }
            looked.await.unwrap_or_else(|_| Err(stopped()))
        }
    }

    fn ask(&self, scope: Scope, waiter: Waiter) -> bool {
        self.requests.send(Request::Look(scope, waiter)).is_ok()
    }
}

fn one(key: &str) -> Scope {
    Scope::Projects(BTreeSet::from([key.to_owned()]))
}

#[derive(PartialEq, Eq)]
struct Looked {
    repository: String,
    default_branch: String,
    heads: String,
}

#[derive(Clone)]
pub struct Checking {
    pub checks: Checks,
    pub every: Duration,
}

impl Default for Checking {
    fn default() -> Checking {
        Checking {
            checks: Checks::GitHub,
            every: CHECKS_EVERY,
        }
    }
}

enum CommitCheck {
    Passed(Vec<Check>),
    Pending {
        backoff_attempts: u32,
        next_check: Instant,
    },
}

enum CommitDecision {
    Query,
    UsePassed(Vec<Check>),
    Skip,
}

struct Memory {
    looked: BTreeMap<String, Looked>,
    unreadable: BTreeSet<String>,
    git_limit: Duration,
    checking: Checking,
    checked: BTreeMap<String, Instant>,
    commit_checks: BTreeMap<(String, String), CommitCheck>,
    rate_limited_until: Option<Instant>,
    unchecked: BTreeSet<String>,
}

struct Triggers {
    queue: mpsc::UnboundedReceiver<Request>,
    ticks: Interval,
    commits: Option<broadcast::Receiver<crate::store::Commit>>,
}

impl Watcher {
    pub fn start(
        store: Store,
        every: Duration,
        git_limit: Duration,
        read_wait: Duration,
    ) -> Watcher {
        Watcher::start_checking(store, every, git_limit, read_wait, Checking::default())
    }

    pub fn start_checking(
        store: Store,
        every: Duration,
        git_limit: Duration,
        read_wait: Duration,
        checking: Checking,
    ) -> Watcher {
        let (requests, queue) = mpsc::unbounded_channel();
        let mut ticks = tokio::time::interval_at(Instant::now() + every, every);
        ticks.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut triggers = Triggers {
            queue,
            ticks,
            commits: Some(store.subscribe()),
        };
        let task = tokio::spawn(async move {
            let mut memory = Memory {
                looked: BTreeMap::new(),
                unreadable: BTreeSet::new(),
                git_limit,
                checking,
                checked: BTreeMap::new(),
                commit_checks: BTreeMap::new(),
                rate_limited_until: None,
                unchecked: BTreeSet::new(),
            };
            let mut phase = Phase::Observing(Looking::of(Scope::Every, None));
            loop {
                phase = match phase {
                    Phase::Idle => triggers.next_look().await,
                    Phase::Observing(looking) => {
                        triggers.observe(&store, &mut memory, looking).await
                    }
                    Phase::Stopping => return,
                };
            }
        });
        Watcher {
            looks: Looks {
                requests,
                wait: read_wait,
            },
            task,
        }
    }

    pub fn looks(&self) -> Looks {
        self.looks.clone()
    }

    pub async fn look(&self) {
        let (done, looked) = oneshot::channel();
        if self.looks.ask(Scope::Every, Waiter::Done(done)) {
            let _ = looked.await;
        }
    }

    pub async fn stop(self) {
        let _ = self.looks.requests.send(Request::Stop);
        let _ = self.task.await;
    }
}

impl Triggers {
    async fn next_look(&mut self) -> Phase {
        loop {
            tokio::select! {
                biased;
                request = self.queue.recv() => return match request {
                    Some(Request::Look(scope, done)) => Phase::Observing(Looking::of(scope, Some(done))),
                    Some(Request::Stop) | None => Phase::Stopping,
                },
                _ = self.ticks.tick() => return Phase::Observing(Looking::of(Scope::Every, None)),
                moved = holder_moved(&mut self.commits) => {
                    if moved {
                        return Phase::Observing(Looking::of(Scope::Every, None));
                    }
                }
            }
        }
    }

    async fn observe(&mut self, store: &Store, memory: &mut Memory, current: Looking) -> Phase {
        let looking = look(store, memory, &current.scope);
        tokio::pin!(looking);
        let mut again: Option<Looking> = None;
        let report = loop {
            tokio::select! {
                biased;
                request = self.queue.recv() => match request {
                    Some(Request::Look(scope, done)) => {
                        again = Some(match again {
                            Some(next) => next.join(scope, done),
                            None => Looking::of(scope, Some(done)),
                        });
                    }
                    Some(Request::Stop) | None => return Phase::Stopping,
                },
                report = &mut looking => break report,
            }
        };
        for waiter in current.waiting {
            waiter.answer(&report);
        }
        match again {
            Some(next) => Phase::Observing(next),
            None => Phase::Idle,
        }
    }
}

async fn holder_moved(commits: &mut Option<broadcast::Receiver<crate::store::Commit>>) -> bool {
    let Some(receiver) = commits else {
        return std::future::pending().await;
    };
    match receiver.recv().await {
        Ok(commit) => MOVES_OF_A_HOLDER.contains(&commit.operation.as_str()),
        Err(RecvError::Lagged(_)) => true,
        Err(RecvError::Closed) => {
            *commits = None;
            false
        }
    }
}

async fn look(store: &Store, memory: &mut Memory, scope: &Scope) -> Report {
    let mut report = Report::new();
    let Ok(projects) = landings::watched(store).await else {
        return report;
    };
    memory
        .looked
        .retain(|key, _| projects.iter().any(|project| project.key == *key));
    memory
        .checked
        .retain(|key, _| projects.iter().any(|project| project.key == *key));
    memory
        .commit_checks
        .retain(|(key, _), _| projects.iter().any(|project| project.key == *key));
    for project in projects.iter().filter(|project| scope.covers(&project.key)) {
        let outcome = watch(store, project, memory).await;
        match &outcome {
            Ok(_) => {
                memory.unreadable.remove(&project.key);
            }
            Err(problem) => {
                if memory.unreadable.insert(project.key.clone()) {
                    eprintln!(
                        "quadratique: the ref watcher skips the project {}: {problem}",
                        project.key
                    );
                }
            }
        }
        if outcome.is_ok() && memory.checks_due(&project.key, Instant::now()) {
            let result = check(store, project, memory).await;
            match result {
                Ok(true) => {
                    memory.mark_checked(&project.key, Instant::now());
                    memory.unchecked.remove(&project.key);
                }
                Ok(false) => {
                    memory.unchecked.remove(&project.key);
                }
                Err(problem) => {
                    memory.mark_checked(&project.key, Instant::now());
                    if memory.unchecked.insert(project.key.clone()) {
                        eprintln!(
                            "quadratique: the ref watcher cannot read the checks of the project {}: {problem}",
                            project.key
                        );
                    }
                }
            }
        }
        report.insert(project.key.clone(), outcome);
    }
    report
}

fn backoff_delay(every: Duration, attempts: u32) -> Duration {
    let shift = attempts.saturating_sub(1).min(7);
    every
        .saturating_mul(1u32 << shift)
        .min(every.saturating_mul(MAX_BACKOFF_FACTOR))
}

impl Memory {
    fn is_rate_limited(&self, now: Instant) -> bool {
        self.rate_limited_until.is_some_and(|until| now < until)
    }

    fn pause_checks(&mut self, retry_after: Duration, now: Instant) {
        self.rate_limited_until = Some(now + retry_after);
    }

    fn checks_due(&self, key: &str, now: Instant) -> bool {
        if self.is_rate_limited(now) {
            return false;
        }
        self.checked
            .get(key)
            .is_none_or(|last| now.duration_since(*last) >= self.checking.every)
    }

    fn mark_checked(&mut self, key: &str, now: Instant) {
        self.checked.insert(key.to_owned(), now);
    }

    fn commit_decision(&self, project: &str, commit: &str, now: Instant) -> CommitDecision {
        match self
            .commit_checks
            .get(&(project.to_owned(), commit.to_owned()))
        {
            None => CommitDecision::Query,
            Some(CommitCheck::Passed(checks)) => CommitDecision::UsePassed(checks.clone()),
            Some(CommitCheck::Pending { next_check, .. }) if now >= *next_check => {
                CommitDecision::Query
            }
            Some(CommitCheck::Pending { .. }) => CommitDecision::Skip,
        }
    }

    fn record_commit_verdict(
        &mut self,
        project: &str,
        commit: &str,
        verdict: &Verdict,
        now: Instant,
    ) {
        match verdict {
            Verdict::Passed { checks, .. } => {
                self.commit_checks.insert(
                    (project.to_owned(), commit.to_owned()),
                    CommitCheck::Passed(checks.clone()),
                );
            }
            Verdict::Waiting { running: true } => {
                self.commit_checks.insert(
                    (project.to_owned(), commit.to_owned()),
                    CommitCheck::Pending {
                        backoff_attempts: 0,
                        next_check: now + self.checking.every,
                    },
                );
            }
            Verdict::Waiting { running: false } | Verdict::Failed { .. } => {
                self.record_commit_backoff(project, commit, now);
            }
        }
    }

    fn record_commit_backoff(&mut self, project: &str, commit: &str, now: Instant) {
        let key = (project.to_owned(), commit.to_owned());
        let previous = match self.commit_checks.get(&key) {
            Some(CommitCheck::Pending {
                backoff_attempts, ..
            }) => *backoff_attempts,
            _ => 0,
        };
        let attempts = previous.saturating_add(1);
        let delay = backoff_delay(self.checking.every, attempts);
        self.commit_checks.insert(
            key,
            CommitCheck::Pending {
                backoff_attempts: attempts,
                next_check: now + delay,
            },
        );
    }
}

async fn check(store: &Store, project: &Watched, memory: &mut Memory) -> Result<bool, String> {
    let refused = |refused| format!("{refused:?}");
    let waiting = checks::waiting(store, &project.key)
        .await
        .map_err(refused)?;
    if waiting.is_empty() {
        memory
            .commit_checks
            .retain(|(key, _), _| key != &project.key);
        return Ok(false);
    }
    let repository = Repository::at(&project.repository, memory.git_limit);
    let Some(web_address) = remote::web_address(&repository, &project.default_branch).await else {
        return Err("its repository has no remote on github.com".into());
    };
    let remote = remote::remote_of(&repository, &project.default_branch).await;
    let on_github = format!("refs/remotes/{remote}/{}", project.default_branch);
    let Some(github_tip) = repository
        .commit_of(&on_github)
        .await
        .map_err(|error| error.to_string())?
    else {
        return Err(format!("it has no {on_github}: fetch it"));
    };
    let mut landing_commits: BTreeMap<String, Option<String>> = BTreeMap::new();
    let mut verdicts: BTreeMap<String, Verdict> = BTreeMap::new();
    let mut seen_commits: BTreeSet<String> = BTreeSet::new();
    let mut first_problem = None;
    for issue in waiting {
        let mut passed = Vec::new();
        let mut judged = BTreeSet::new();
        let mut settled = true;
        for landed in &issue.landed {
            let commit = match landing_commits.get(landed) {
                Some(commit) => commit.clone(),
                None => match landing_commit(&repository, landed, &github_tip).await {
                    Ok(commit) => {
                        landing_commits.insert(landed.clone(), commit.clone());
                        commit
                    }
                    Err(problem) => {
                        first_problem.get_or_insert(problem);
                        settled = false;
                        continue;
                    }
                },
            };
            let Some(commit) = commit else {
                settled = false;
                continue;
            };
            if !judged.insert(commit.clone()) {
                continue;
            }
            seen_commits.insert(commit.clone());
            if !verdicts.contains_key(&commit) {
                match memory.commit_decision(&project.key, &commit, Instant::now()) {
                    CommitDecision::UsePassed(runs) => {
                        verdicts.insert(
                            commit.clone(),
                            Verdict::Passed {
                                commit: commit.clone(),
                                checks: runs,
                            },
                        );
                    }
                    CommitDecision::Skip => {
                        settled = false;
                        continue;
                    }
                    CommitDecision::Query => {
                        match verdict_on(&repository, &web_address, project, &commit, memory).await
                        {
                            Ok(verdict) => {
                                memory.record_commit_verdict(
                                    &project.key,
                                    &commit,
                                    &verdict,
                                    Instant::now(),
                                );
                                verdicts.insert(commit.clone(), verdict);
                            }
                            Err(ChecksError::RateLimited {
                                retry_after,
                                message,
                            }) => {
                                memory.pause_checks(retry_after, Instant::now());
                                return Err(message);
                            }
                            Err(ChecksError::Other(problem)) => {
                                memory.record_commit_backoff(&project.key, &commit, Instant::now());
                                first_problem.get_or_insert(problem);
                                settled = false;
                                continue;
                            }
                        }
                    }
                }
            }
            match verdicts[&commit].clone() {
                Verdict::Passed {
                    commit,
                    checks: runs,
                } => passed.push((commit, runs)),
                Verdict::Failed {
                    commit,
                    checks: failed,
                } => {
                    settled = false;
                    checks::failed(store, project, &issue.issue, &commit, &failed)
                        .await
                        .map_err(refused)?;
                }
                Verdict::Waiting { .. } => settled = false,
            }
        }
        if settled {
            checks::passed(store, project, &issue.issue, &passed)
                .await
                .map_err(refused)?;
        }
    }
    memory
        .commit_checks
        .retain(|(key, commit), _| key != &project.key || seen_commits.contains(commit));
    first_problem.map_or(Ok(true), Err)
}

/// The commit of GitHub's default branch that brought `landed` in; `None` while that branch
/// lacks it, since GitHub's checks of the commit can then only come from another branch.
async fn landing_commit(
    repository: &Repository,
    landed: &str,
    github_tip: &str,
) -> Result<Option<String>, String> {
    let git = |error: GitError| error.to_string();
    if !repository.reaches(landed, github_tip).await.map_err(git)? {
        return Ok(None);
    }
    repository
        .first_parent_landing(landed, github_tip)
        .await
        .map(Some)
        .map_err(git)
}

async fn verdict_on(
    repository: &Repository,
    web_address: &str,
    project: &Watched,
    commit: &str,
    memory: &Memory,
) -> Result<Verdict, ChecksError> {
    let found = memory
        .checking
        .checks
        .of(
            web_address,
            commit,
            &project.default_branch,
            memory.git_limit,
        )
        .await?;
    let expects_actions = repository
        .may_trigger_push_workflow(commit)
        .await
        .unwrap_or(true);
    Ok(Verdict::of(commit.to_owned(), found, expects_actions))
}

async fn watch(
    store: &Store,
    project: &Watched,
    memory: &mut Memory,
) -> Result<Confirmed, LookFailed> {
    let repository = Repository::at(&project.repository, memory.git_limit);
    let heads = repository.heads().await?;
    let confirmed = Confirmed {
        repository: project.repository.clone(),
        default_branch: project.default_branch.clone(),
        tips: landing_tips(&heads, &project.default_branch),
    };
    let looked = Looked {
        repository: project.repository.clone(),
        default_branch: project.default_branch.clone(),
        heads,
    };
    if memory.looked.get(&project.key) == Some(&looked) {
        return Ok(confirmed);
    }
    let known = project
        .known
        .as_ref()
        .filter(|known| continues(known, &project.repository, &project.default_branch));
    let seen = repository
        .look_at(&looked.heads, &project.default_branch, known)
        .await?;
    if let Some(seen) = seen {
        let (observed, next) = step(project.known.as_ref(), &seen);
        let mut landed = Vec::new();
        for observed in observed {
            landed.extend(confirm(&repository, observed, &project.claims).await?);
        }
        let refused = |refused| LookFailed::Failed(format!("{refused:?}"));
        landings::settle(store, project, landed)
            .await
            .map_err(refused)?;
        landings::save(store, project, next)
            .await
            .map_err(refused)?;
    }
    memory.looked.insert(project.key.clone(), looked);
    Ok(confirmed)
}

async fn confirm(
    repository: &Repository,
    observed: Observed,
    claims: &[ClaimedWork],
) -> Result<Vec<Landed>, GitError> {
    let mut landed = Vec::new();
    let place = observed.place;
    for candidate in observed.branches {
        let carried = candidate.work == candidate.tip
            || repository.reaches(&candidate.work, &candidate.tip).await?;
        if !carried {
            continue;
        }
        let mut since_claim = Vec::new();
        for claim in claims
            .iter()
            .filter(|claim| claim.branch == candidate.branch)
        {
            if claim.tip_at_start != candidate.work
                && repository
                    .reaches(&claim.tip_at_start, &candidate.work)
                    .await?
            {
                since_claim.push(claim.clone());
            }
        }
        landed.push(Landed::Branch {
            branch: candidate.branch,
            tip: candidate.tip,
            claims: since_claim,
            place: place.clone(),
        });
    }
    landed.extend(observed.trailers.into_iter().map(|commit| Landed::Trailer {
        commit: commit.hash,
        refs: commit.refs,
        place: place.clone(),
    }));
    Ok(landed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::git::checks::State;

    fn memory_with(every: Duration) -> Memory {
        Memory {
            looked: BTreeMap::new(),
            unreadable: BTreeSet::new(),
            git_limit: Duration::from_secs(3),
            checking: Checking {
                checks: Checks::GitHub,
                every,
            },
            checked: BTreeMap::new(),
            commit_checks: BTreeMap::new(),
            rate_limited_until: None,
            unchecked: BTreeSet::new(),
        }
    }

    #[test]
    fn backoff_doubles_per_attempt_and_caps_at_one_hour_for_default_cadence() {
        assert_eq!(backoff_delay(CHECKS_EVERY, 1), Duration::from_secs(30));
        assert_eq!(backoff_delay(CHECKS_EVERY, 2), Duration::from_secs(60));
        assert_eq!(backoff_delay(CHECKS_EVERY, 3), Duration::from_secs(120));
        assert_eq!(backoff_delay(CHECKS_EVERY, 4), Duration::from_secs(240));
        assert_eq!(backoff_delay(CHECKS_EVERY, 7), Duration::from_secs(1920));
        assert_eq!(backoff_delay(CHECKS_EVERY, 8), Duration::from_secs(3600));
        assert_eq!(backoff_delay(CHECKS_EVERY, 20), Duration::from_secs(3600));
        assert_eq!(backoff_delay(Duration::ZERO, 5), Duration::ZERO);
    }

    #[test]
    fn project_cooldown_waits_after_completion_and_rate_limit_pauses_every_project() {
        let mut memory = memory_with(CHECKS_EVERY);
        let start = Instant::now();
        assert!(memory.checks_due("ACID", start));
        let finished = start + Duration::from_secs(40);
        memory.mark_checked("ACID", finished);
        assert!(!memory.checks_due("ACID", finished + Duration::from_secs(29)));
        assert!(memory.checks_due("ACID", finished + Duration::from_secs(30)));

        memory.pause_checks(Duration::from_secs(300), finished);
        assert!(!memory.checks_due("ACID", finished + Duration::from_secs(299)));
        assert!(!memory.checks_due("QUA", finished + Duration::from_secs(299)));
        assert!(memory.checks_due("QUA", finished + Duration::from_secs(300)));
    }

    #[test]
    fn commit_backoff_grows_while_idle_resets_when_running_and_caches_passed() {
        let mut memory = memory_with(CHECKS_EVERY);
        let t0 = Instant::now();
        assert!(matches!(
            memory.commit_decision("ACID", "c1", t0),
            CommitDecision::Query
        ));

        memory.record_commit_verdict("ACID", "c1", &Verdict::Waiting { running: false }, t0);
        assert!(matches!(
            memory.commit_decision("ACID", "c1", t0 + Duration::from_secs(29)),
            CommitDecision::Skip
        ));
        assert!(matches!(
            memory.commit_decision("ACID", "c1", t0 + Duration::from_secs(30)),
            CommitDecision::Query
        ));

        let t1 = t0 + Duration::from_secs(30);
        memory.record_commit_verdict("ACID", "c1", &Verdict::Waiting { running: false }, t1);
        assert!(matches!(
            memory.commit_decision("ACID", "c1", t1 + Duration::from_secs(59)),
            CommitDecision::Skip
        ));
        assert!(matches!(
            memory.commit_decision("ACID", "c1", t1 + Duration::from_secs(60)),
            CommitDecision::Query
        ));

        let t2 = t1 + Duration::from_secs(60);
        memory.record_commit_verdict("ACID", "c1", &Verdict::Waiting { running: true }, t2);
        assert!(matches!(
            memory.commit_decision("ACID", "c1", t2 + Duration::from_secs(30)),
            CommitDecision::Query
        ));

        let t3 = t2 + Duration::from_secs(30);
        let passed = vec![Check {
            name: "ci".into(),
            state: State::Passed,
            url: None,
            from_actions: true,
        }];
        memory.record_commit_verdict(
            "ACID",
            "c1",
            &Verdict::Passed {
                commit: "c1".into(),
                checks: passed.clone(),
            },
            t3,
        );
        match memory.commit_decision("ACID", "c1", t3) {
            CommitDecision::UsePassed(cached) => assert_eq!(cached, passed),
            _ => panic!("expected cached passed verdict"),
        }
    }
}
