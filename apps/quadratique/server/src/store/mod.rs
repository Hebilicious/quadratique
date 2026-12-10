mod backend;
mod bundle;
mod clock;
mod commit_id;
mod delta;
mod engine;
mod error;
mod git;
mod history;
mod json;
mod migrate;
mod readiness;
mod recorded;
mod saved_views;
mod snapshot;
mod transfer;
mod tx;
mod types;
mod view;
mod writer;

pub use backend::{HistoryStore, StoredEvent};
pub use delta::{
    BoardSnapshotState, ChangedDelta, DeltaEntry, IssueDelta, IssueSnapshot, ProjectDelta,
};
pub use engine::{canonical_folder, refuse_git_work_tree};
pub use error::{Kind, StoreError};
pub use git::{ClaimStart, ClaimedWork, GitLanding, GitWatch, GitWork};
pub use recorded::{Recorded, SCHEMA_VERSION, read_recorded};
pub use saved_views::{SavedViewList, SavedViewRecord};
pub use transfer::{
    ExportReport, ImportReport, VerifyReport, export_store, import_store, verify_store,
};
pub use tx::Tx;
pub use types::{
    AsOf, Author, Call, Change, Claim, ClaimFilter, ColumnFilter, Commit, Direction, FieldChange,
    Graph, HolderSession, ImportedLink, IssueColumn, IssueCreated, IssueFields, IssueFilter,
    IssueRecord, KeyOwner, KeyedIssue, Link, NewIssue, NoteRecord, Page, Project, ProjectChanges,
    RelationRecord, SourceRecord, Subject, WaitNode, Workflow, WorkflowStatus, Written,
};
pub use view::View;

use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};
use tokio::sync::{broadcast, oneshot};
use writer::{CommitStream, Job};

use backend::{Cells, SqlBackend};
use readiness::ReadinessGraph;

const COMMIT_STREAM_CAPACITY: usize = 1024;

#[derive(Clone)]
pub struct Store {
    inner: Arc<Inner>,
}

struct Inner {
    path: PathBuf,
    jobs: writer::Jobs,
    readers: Arc<Readers>,
    commits: Arc<CommitStream>,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Store, StoreError> {
        Store::open_with(path.as_ref(), migrate::MIGRATIONS)
    }

    pub(crate) fn open_with(
        path: &Path,
        migrations: &[migrate::Migration],
    ) -> Result<Store, StoreError> {
        let path = engine::database_path(path)?;
        let writer_backend = engine::RusqliteBackend::open_writer(&path)?;
        let readiness = Arc::new(RwLock::new(None));
        let commits = Arc::new(CommitStream::new(COMMIT_STREAM_CAPACITY));
        let jobs = writer::Writer::start(
            writer_backend,
            Arc::clone(&readiness),
            Arc::clone(&commits),
            &path,
            migrations,
        )?;
        Ok(Store {
            inner: Arc::new(Inner {
                readers: Arc::new(Readers {
                    path: path.clone(),
                    idle: Mutex::new(Vec::new()),
                    held: Mutex::new(Vec::new()),
                    readiness,
                    current_schema: migrations.len() as i64,
                    migrations: migrations.to_vec(),
                }),
                path,
                jobs,
                commits,
            }),
        })
    }

    pub fn hold_until_closed(&self, held: impl Send + Sync + 'static) {
        let held: writer::Held = Arc::new(held);
        if let Ok(mut kept) = self.inner.readers.held.lock() {
            kept.push(Arc::clone(&held));
        }
        let job: Job = Box::new(move |writer| writer.hold(held));
        let _ = self.inner.jobs.send(job);
    }

    pub fn path(&self) -> &Path {
        &self.inner.path
    }

    pub async fn write<T, E, F>(&self, call: Call, work: F) -> Result<Written<T>, E>
    where
        T: Send + 'static,
        E: From<StoreError> + Send + 'static,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, E> + Send + 'static,
    {
        let (reply, outcome) = oneshot::channel();
        let job: Job = Box::new(move |writer| {
            let _ = reply.send(writer.write(&call, work));
        });
        self.inner.jobs.send(job).map_err(|_| StoreError::Closed)?;
        outcome.await.map_err(|_| StoreError::Closed)?
    }

    pub async fn read<T, E, F>(&self, as_of: AsOf, work: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<StoreError> + Send + 'static,
        F: for<'c> FnOnce(&View<'c>) -> Result<T, E> + Send + 'static,
    {
        let readers = Arc::clone(&self.inner.readers);
        tokio::task::spawn_blocking(move || readers.read(&as_of, work))
            .await
            .map_err(|_| StoreError::Closed)?
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Commit> {
        self.inner.commits.subscribe().1
    }

    pub fn subscribe_at(&self) -> (i64, broadcast::Receiver<Commit>) {
        self.inner.commits.subscribe()
    }

    pub fn history_store(&self) -> SqliteHistoryStore {
        SqliteHistoryStore {
            readers: Arc::clone(&self.inner.readers),
        }
    }

    #[cfg(test)]
    pub(crate) async fn clear_delta_at(&self, seq: i64) -> Result<(), StoreError> {
        let (reply, outcome) = oneshot::channel();
        let job: Job = Box::new(move |writer| {
            let _ = reply.send(writer.clear_delta_at(seq));
        });
        self.inner.jobs.send(job).map_err(|_| StoreError::Closed)?;
        outcome.await.map_err(|_| StoreError::Closed)?
    }

    #[cfg(test)]
    pub(crate) fn snapshot_every(&self, commits: i64) {
        let job: Job = Box::new(move |writer| writer.set_snapshot_every(commits));
        let _ = self.inner.jobs.send(job);
    }

    #[cfg(test)]
    pub(crate) fn pause_before_commit(
        &self,
    ) -> (std::sync::mpsc::Receiver<()>, std::sync::mpsc::Sender<()>) {
        let (paused_tx, paused_rx) = std::sync::mpsc::channel();
        let (resume_tx, resume_rx) = std::sync::mpsc::channel();
        let pause = writer::Pause {
            paused: paused_tx,
            resume: resume_rx,
        };
        let job: Job = Box::new(move |writer| writer.pause_before_next_commit(pause));
        let _ = self.inner.jobs.send(job);
        (paused_rx, resume_tx)
    }

    #[cfg(test)]
    pub(crate) fn date_next_commit(&self, at: jiff::Timestamp) {
        let job: Job = Box::new(move |writer| writer.date_next_commit(at));
        let _ = self.inner.jobs.send(job);
    }
}

#[cfg(test)]
mod tests;

struct Readers {
    path: PathBuf,
    idle: Mutex<Vec<engine::RusqliteBackend>>,
    held: Mutex<Vec<writer::Held>>,
    readiness: Arc<RwLock<Option<ReadinessGraph>>>,
    current_schema: i64,
    migrations: Vec<migrate::Migration>,
}

impl Readers {
    fn read<T, E, F>(&self, as_of: &AsOf, work: F) -> Result<T, E>
    where
        E: From<StoreError>,
        F: for<'c> FnOnce(&View<'c>) -> Result<T, E>,
    {
        let idle = self.idle.lock().ok().and_then(|mut idle| idle.pop());
        let backend = match idle {
            Some(backend) => backend,
            None => engine::RusqliteBackend::open_reader(&self.path)?,
        };
        backend.execute_batch("BEGIN").map_err(E::from)?;
        let outcome = View::resolve(
            &backend,
            Some(&self.readiness),
            self.current_schema,
            &self.migrations,
            as_of,
        )
        .map_err(E::from)
        .and_then(|view| work(&view));
        let closed = backend.execute_batch("COMMIT").is_ok();
        if closed && let Ok(mut idle) = self.idle.lock() {
            idle.push(backend);
        }
        outcome
    }
}

#[derive(Clone)]
pub struct SqliteHistoryStore {
    readers: Arc<Readers>,
}

impl HistoryStore for SqliteHistoryStore {
    fn snapshot_at_or_before(
        &self,
        seq: i64,
    ) -> Pin<
        Box<
            dyn std::future::Future<Output = Result<Option<snapshot::BoardSnapshot>, StoreError>>
                + Send
                + '_,
        >,
    > {
        Box::pin(async move {
            let readers = Arc::clone(&self.readers);
            tokio::task::spawn_blocking(move || {
                readers.read(&AsOf::Now, |view| {
                    let Some(row) = view.backend().query_one(
                        "SELECT seq FROM snapshots WHERE seq <= ? ORDER BY seq DESC LIMIT 1",
                        &[seq.into()],
                    )?
                    else {
                        return Ok(None);
                    };
                    let snap_seq = Cells(&row).int(0);
                    snapshot::read_snapshot(
                        view.backend(),
                        snap_seq,
                        view.current_schema(),
                        view.migrations(),
                    )
                })
            })
            .await
            .map_err(|_| StoreError::Closed)?
        })
    }

    fn events_in_range(
        &self,
        from_exclusive: i64,
        to_inclusive: i64,
    ) -> Pin<Box<dyn std::future::Future<Output = Result<Vec<StoredEvent>, StoreError>> + Send + '_>>
    {
        Box::pin(async move {
            let readers = Arc::clone(&self.readers);
            tokio::task::spawn_blocking(move || {
                readers.read(&AsOf::Now, |view| {
                    let rows = view.backend().query(
                        "SELECT seq, commit_id, schema_version, at, author, operation, reason, branch, worktree, patch \
                         FROM events WHERE seq > ? AND seq <= ? ORDER BY seq ASC",
                        &[from_exclusive.into(), to_inclusive.into()],
                    )?;
                    Ok(rows
                        .iter()
                        .map(|row| {
                            let c = Cells(row);
                            StoredEvent {
                                seq: c.int(0),
                                commit_id: c.text(1),
                                schema_version: c.int(2),
                                at: c.text(3),
                                author: c.text(4),
                                operation: c.text(5),
                                reason: c.opt_text(6),
                                branch: c.opt_text(7),
                                worktree: c.opt_text(8),
                                patch: c.text(9),
                            }
                        })
                        .collect())
                })
            })
            .await
            .map_err(|_| StoreError::Closed)?
        })
    }
}
