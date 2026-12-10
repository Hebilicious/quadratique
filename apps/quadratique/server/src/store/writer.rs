use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, RwLock};

use tokio::sync::{broadcast, mpsc};

use super::backend::{Cells, SqlBackend, in_transaction, read_head_seq};
use super::bundle::{EventWrite, insert_event_with_subjects};
use super::clock::Clock;
use super::commit_id;
use super::engine::RusqliteBackend;
use super::error::StoreError;
use super::migrate::{self, Migration, Version, schema_version};
use super::readiness::ReadinessGraph;
use super::snapshot::{
    DEFAULT_SNAPSHOT_EVERY, RETAINED_HOT_SNAPSHOTS, SNAPSHOT_CHUNK_SIZE, prune_hot_snapshots,
    read_live_slim_state, write_snapshot,
};
use super::tx::Tx;
use super::types::{Call, Commit, Written};
use super::view::View;

pub(crate) type Job = Box<dyn FnOnce(&mut Writer) + Send>;
pub(crate) type Held = Arc<dyn Send + Sync>;

pub(crate) struct Jobs {
    queue: mpsc::UnboundedSender<Job>,
    _thread: Joined,
}

impl Jobs {
    pub(crate) fn send(&self, job: Job) -> Result<(), mpsc::error::SendError<Job>> {
        self.queue.send(job)
    }
}

struct Joined(Option<std::thread::JoinHandle<()>>);

impl Drop for Joined {
    fn drop(&mut self) {
        if let Some(thread) = self.0.take()
            && thread.thread().id() != std::thread::current().id()
        {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
pub(crate) struct Pause {
    pub(crate) paused: std::sync::mpsc::Sender<()>,
    pub(crate) resume: std::sync::mpsc::Receiver<()>,
}

pub(crate) struct CommitStream {
    published_seq: std::sync::Mutex<i64>,
    sender: broadcast::Sender<Commit>,
}

impl CommitStream {
    pub(crate) fn new(capacity: usize) -> Self {
        let (sender, _) = broadcast::channel(capacity);
        Self {
            published_seq: std::sync::Mutex::new(0),
            sender,
        }
    }

    pub(crate) fn set_initial(&self, seq: i64) {
        let mut published = self
            .published_seq
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *published = seq;
    }

    pub(crate) fn publish(&self, commit: Commit) {
        let mut published = self
            .published_seq
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        *published = commit.seq;
        let _ = self.sender.send(commit);
    }

    pub(crate) fn subscribe(&self) -> (i64, broadcast::Receiver<Commit>) {
        let published = self
            .published_seq
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        (*published, self.sender.subscribe())
    }
}

pub(crate) struct Writer {
    backend: RusqliteBackend,
    readiness: Arc<RwLock<Option<ReadinessGraph>>>,
    clock: Clock,
    commits: Arc<CommitStream>,
    current_schema: i64,
    migrations: Vec<Migration>,
    snapshot_every: i64,
    held: Vec<Held>,
    #[cfg(test)]
    next_commit_at: Option<String>,
    #[cfg(test)]
    pause_before_commit: Option<Pause>,
}

const STORE_ACTOR: &str = r#"{"harness":"quadratique","kind":"agent","name":"quadratique"}"#;

impl Writer {
    pub(crate) fn start(
        backend: RusqliteBackend,
        readiness: Arc<RwLock<Option<ReadinessGraph>>>,
        commits: Arc<CommitStream>,
        path: &Path,
        migrations: &[Migration],
    ) -> Result<Jobs, StoreError> {
        let mut writer = Writer {
            backend,
            readiness,
            clock: Clock::default(),
            commits,
            current_schema: migrations.len() as i64,
            migrations: migrations.to_vec(),
            snapshot_every: DEFAULT_SNAPSHOT_EVERY,
            held: Vec::new(),
            #[cfg(test)]
            next_commit_at: None,
            #[cfg(test)]
            pause_before_commit: None,
        };
        writer.prepare(path)?;
        let (jobs, mut queue) = mpsc::unbounded_channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("quadratique-store-writer".into())
            .spawn(move || {
                while let Some(job) = queue.blocking_recv() {
                    let served = catch_unwind(AssertUnwindSafe(|| job(&mut writer)));
                    if served.is_err() {
                        if let Ok(mut guard) = writer.readiness.write() {
                            *guard = None;
                        }
                        if let Ok(rehydrated) = ReadinessGraph::hydrate(&writer.backend)
                            && let Ok(mut guard) = writer.readiness.write()
                        {
                            *guard = Some(rehydrated);
                        }
                    }
                }
            })?;
        Ok(Jobs {
            queue: jobs,
            _thread: Joined(Some(thread)),
        })
    }

    pub(crate) fn hold(&mut self, held: Held) {
        self.held.push(held);
    }

    fn prepare(&mut self, path: &Path) -> Result<(), StoreError> {
        let found = schema_version(&self.backend)?;
        match migrate::compare(found, &self.migrations) {
            Version::Current => {}
            Version::Behind(version) => {
                let mut start_index = version;
                if version == 0 {
                    let first = self
                        .migrations
                        .first()
                        .copied()
                        .ok_or_else(|| StoreError::Corrupt("no v1 migration defined".into()))?;
                    in_transaction(&self.backend, |tx_backend| {
                        (first.apply)(tx_backend)?;
                        migrate::set_schema_version(tx_backend, 1)
                    })?;
                    start_index = 1;
                }
                let remaining: Vec<Migration> = self.migrations[start_index..].to_vec();
                for migration in remaining {
                    self.migrate_step(&migration)?;
                }
            }
            Version::Ahead(found) => {
                return Err(StoreError::NewerStore {
                    path: path.to_path_buf(),
                    found,
                    known: self.migrations.len() as i64,
                });
            }
        }
        let last_at = self
            .backend
            .query_one("SELECT max(at) FROM events", &[])?
            .and_then(|row| Cells(&row).opt_text(0));
        self.clock = Clock::after(last_at.as_deref());
        let hydrated = ReadinessGraph::hydrate(&self.backend)?;
        self.commits.set_initial(hydrated.seq());
        if let Ok(mut guard) = self.readiness.write() {
            *guard = Some(hydrated);
        }
        Ok(())
    }

    fn migrate_step(&mut self, migration: &Migration) -> Result<(), StoreError> {
        let at = self.next_at();
        in_transaction(&self.backend, |tx_backend| {
            migrate::apply_upgrade_step(
                tx_backend,
                migration,
                &at,
                STORE_ACTOR,
                SNAPSHOT_CHUNK_SIZE,
            )?;
            prune_hot_snapshots(tx_backend, RETAINED_HOT_SNAPSHOTS)
        })
    }

    fn next_at(&mut self) -> String {
        #[cfg(test)]
        if let Some(at) = self.next_commit_at.take() {
            return at;
        }
        self.clock.next()
    }

    pub(crate) fn write<T, E, F>(&mut self, call: &Call, work: F) -> Result<Written<T>, E>
    where
        E: From<StoreError>,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, E>,
    {
        let at = self.next_at();
        #[cfg(test)]
        let pause = self.pause_before_commit.take();

        let schema = self.current_schema;
        let migrations = &self.migrations;
        let snapshot_every = self.snapshot_every;
        let mut work = Some(work);
        #[cfg(test)]
        let mut pause = pause;

        let outcome = in_transaction(&self.backend, |tx_backend| -> Result<_, E> {
            let head_seq = read_head_seq(tx_backend).map_err(E::from)?;
            let next_seq = head_seq + 1;
            let view = View::live_with_cache(tx_backend, None, schema, migrations, true)
                .map_err(E::from)?;
            let mut tx = Tx::new(view, at.clone(), next_seq);
            let value = (work.take().expect("write closure runs once"))(&mut tx)?;
            let Some(finished) = tx.finish().map_err(E::from)? else {
                return Ok((value, None));
            };
            let commit_id = commit_id::generate(next_seq).map_err(E::from)?;
            let reason = finished.reason.or_else(|| call.reason.clone());
            let patch_json = serde_json::to_string(&finished.patch)
                .map_err(|error| StoreError::Corrupt(error.to_string()))
                .map_err(E::from)?;
            let delta_json = serde_json::to_string(&finished.delta)
                .map_err(|error| StoreError::Corrupt(error.to_string()))
                .map_err(E::from)?;

            insert_event_with_subjects(
                tx_backend,
                &EventWrite {
                    seq: next_seq,
                    commit_id: &commit_id,
                    schema_version: schema,
                    at: &at,
                    author: call.author.record(),
                    operation: &call.operation,
                    reason: reason.as_deref(),
                    branch: call.branch.as_deref(),
                    worktree: call.worktree.as_deref(),
                    patch_json: &patch_json,
                    delta_json: &delta_json,
                    subject_issues: &finished.subject_issues,
                    subject_projects: &finished.subject_projects,
                },
            )
            .map_err(E::from)?;

            if snapshot_every > 0 && next_seq % snapshot_every == 0 {
                let snap = read_live_slim_state(tx_backend).map_err(E::from)?;
                write_snapshot(tx_backend, &snap, SNAPSHOT_CHUNK_SIZE).map_err(E::from)?;
                prune_hot_snapshots(tx_backend, RETAINED_HOT_SNAPSHOTS).map_err(E::from)?;
            }

            #[cfg(test)]
            if let Some(pause) = pause.take() {
                let _ = pause.paused.send(());
                let _ = pause.resume.recv();
            }

            let commit = Commit {
                seq: next_seq,
                hash: commit_id,
                at: at.clone(),
                author: call.author.record().to_owned(),
                operation: call.operation.clone(),
                reason,
                branch: call.branch.clone(),
                worktree: call.worktree.clone(),
                issues: finished.issue_keys,
                projects: finished.project_keys,
                delta: Some(Arc::new(finished.delta)),
            };
            Ok((value, Some((commit, finished.patch))))
        })?;

        let (value, committed) = outcome;
        if let Some((commit, patch)) = committed {
            if let Ok(mut guard) = self.readiness.write() {
                match guard.as_mut() {
                    Some(graph) if graph.seq() + 1 == commit.seq => {
                        if graph.apply_patch(commit.seq, &patch).is_err() {
                            *guard = None;
                        }
                    }
                    _ => *guard = None,
                }
            }
            self.commits.publish(commit.clone());
            return Ok(Written {
                value,
                commit: Some(commit),
            });
        }
        Ok(Written {
            value,
            commit: None,
        })
    }

    #[cfg(test)]
    pub(crate) fn clear_delta_at(&mut self, seq: i64) -> Result<(), StoreError> {
        self.backend.execute(
            "UPDATE events SET changed_delta = '' WHERE seq = ?",
            &[seq.into()],
        )?;
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn set_snapshot_every(&mut self, commits: i64) {
        self.snapshot_every = commits;
    }

    #[cfg(test)]
    pub(crate) fn pause_before_next_commit(&mut self, pause: Pause) {
        self.pause_before_commit = Some(pause);
    }

    #[cfg(test)]
    pub(crate) fn date_next_commit(&mut self, at: jiff::Timestamp) {
        self.next_commit_at = Some(super::clock::format(at));
    }
}
