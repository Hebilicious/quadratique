mod engine;
mod recorded;
mod transfer;
mod writer;

pub(crate) use quadratique_core::store::{backend, error, migrate, readiness, snapshot};
#[cfg(test)]
pub(crate) use quadratique_core::store::{bundle, commit_id, json};

pub use engine::{canonical_folder, refuse_git_work_tree};
pub use quadratique_core::store::{
    AsOf, AssigneeFilter, Author, BoardSnapshotState, Bundle, Call, Change, ChangedDelta, Claim,
    ClaimFilter, ClaimStart, ClaimedWork, ColumnFilter, Commit, DeltaEntry, Direction, FieldChange,
    GitLanding, GitWatch, GitWork, Graph, HistoryStore, HolderSession, ImportedLink, IssueColumn,
    IssueCreated, IssueDelta, IssueFields, IssueFilter, IssueRecord, IssueSnapshot, KeyOwner,
    KeyedIssue, Kind, Link, MAX_IMPORT_COMPRESSED_BYTES, MAX_IMPORT_UNCOMPRESSED_BYTES, NewIssue,
    NoteRecord, Page, Project, ProjectChanges, ProjectDelta, RelationRecord, SCHEMA_VERSION,
    SavedViewList, SavedViewRecord, SourceRecord, SqlBackend, StoreError, StoredEvent, Subject, Tx,
    View, WaitNode, Workflow, WorkflowStatus, Written, export_summary_from_jsonl, gunzip_limited,
    gzip_bytes, is_gzip_bytes,
};
pub use recorded::{Recorded, read_recorded};
pub use transfer::{
    ExportReport, ImportReport, VerifyReport, export_store, import_store, verify_store,
};

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::{Arc, Mutex, RwLock};

use futures::StreamExt;
use quadratique_core::store::{CommitEvent, CommitReceiver, ReadWork, StoreDriver, WriteWork};
use tokio::sync::{broadcast, oneshot};
use writer::{CommitStream, Job};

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
        let commits = Arc::new(CommitStream::new(COMMIT_STREAM_CAPACITY));
        let (jobs, readiness) =
            writer::Writer::start(writer_backend, Arc::clone(&commits), &path, migrations)?;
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

    pub fn core(&self) -> quadratique_core::store::Store {
        quadratique_core::store::Store::from_driver(Arc::new(self.clone()))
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

    async fn dispatch<R: Send + 'static>(
        &self,
        work: impl FnOnce(&mut writer::Writer) -> R + Send + 'static,
    ) -> Result<R, StoreError> {
        let (reply, outcome) = oneshot::channel();
        let job: Job = Box::new(move |writer| {
            let _ = reply.send(work(writer));
        });
        self.inner.jobs.send(job).map_err(|_| StoreError::Closed)?;
        outcome.await.map_err(|_| StoreError::Closed)
    }

    pub async fn write<T, E, F>(&self, call: Call, work: F) -> Result<Written<T>, E>
    where
        T: Send + 'static,
        E: From<StoreError> + Send + 'static,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, E> + Send + 'static,
    {
        self.dispatch(move |writer| writer.write(&call, work))
            .await?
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

    pub async fn auth_write<T, E, F>(&self, work: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<StoreError> + Send + 'static,
        F: FnOnce(&dyn SqlBackend) -> Result<T, E> + Send + 'static,
    {
        self.dispatch(move |writer| writer.with_backend(work))
            .await?
    }

    pub async fn auth_read<T, E, F>(&self, work: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<StoreError> + Send + 'static,
        F: FnOnce(&dyn SqlBackend) -> Result<T, E> + Send + 'static,
    {
        let readers = Arc::clone(&self.inner.readers);
        tokio::task::spawn_blocking(move || readers.with_backend(work))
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
        self.dispatch(move |writer| writer.clear_delta_at(seq))
            .await?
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

impl From<Store> for quadratique_core::store::Store {
    fn from(store: Store) -> Self {
        store.core()
    }
}

impl From<&Store> for quadratique_core::store::Store {
    fn from(store: &Store) -> Self {
        store.core()
    }
}

fn commit_receiver(rx: broadcast::Receiver<Commit>) -> CommitReceiver {
    futures::stream::unfold(Some(rx), |slot| async move {
        let mut rx = slot?;
        match rx.recv().await {
            Ok(commit) => Some((CommitEvent::Commit(Box::new(commit)), Some(rx))),
            Err(broadcast::error::RecvError::Lagged(skipped)) => {
                Some((CommitEvent::Lagged(skipped), Some(rx)))
            }
            Err(broadcast::error::RecvError::Closed) => None,
        }
    })
    .boxed()
}

impl StoreDriver for Store {
    fn write_erased<'a>(
        &'a self,
        call: Call,
        work: WriteWork,
    ) -> Pin<Box<dyn Future<Output = Result<Option<Commit>, StoreError>> + Send + 'a>> {
        Box::pin(async move {
            self.dispatch(move |writer| writer.write_erased(&call, work))
                .await?
        })
    }

    fn read_erased<'a>(
        &'a self,
        as_of: AsOf,
        work: ReadWork,
    ) -> Pin<Box<dyn Future<Output = Result<(), StoreError>> + Send + 'a>> {
        Box::pin(self.read(as_of, work))
    }

    fn subscribe(&self) -> CommitReceiver {
        commit_receiver(self.subscribe())
    }

    fn subscribe_at(&self) -> (i64, CommitReceiver) {
        let (seq, rx) = self.subscribe_at();
        (seq, commit_receiver(rx))
    }

    fn history_store(&self) -> Option<Arc<dyn HistoryStore>> {
        Some(Arc::new(self.history_store()))
    }

    fn unversioned_read_erased<'a>(
        &'a self,
        work: quadratique_core::store::BackendWork,
    ) -> Pin<Box<dyn Future<Output = Result<(), StoreError>> + Send + 'a>> {
        Box::pin(self.auth_read(work))
    }

    fn unversioned_write_erased<'a>(
        &'a self,
        work: quadratique_core::store::BackendWork,
    ) -> Pin<Box<dyn Future<Output = Result<(), StoreError>> + Send + 'a>> {
        Box::pin(self.auth_write(work))
    }

    fn export_bundle<'a>(
        &'a self,
        gzip: bool,
    ) -> Pin<Box<dyn Future<Output = Result<(Vec<u8>, ExportReport), StoreError>> + Send + 'a>>
    {
        Box::pin(self.auth_read(move |backend| {
            let schema = migrate::schema_version(backend)?;
            quadratique_core::store::export_backend_bytes(backend, schema, gzip)
        }))
    }

    fn import_bundle<'a>(
        &'a self,
        bundle: Bundle,
        force: bool,
    ) -> Pin<Box<dyn Future<Output = Result<ImportReport, StoreError>> + Send + 'a>> {
        Box::pin(async move {
            self.dispatch(move |writer| writer.import_bundle(&bundle, force))
                .await?
        })
    }

    fn verify_bundle<'a>(
        &'a self,
    ) -> Pin<Box<dyn Future<Output = Result<VerifyReport, StoreError>> + Send + 'a>> {
        Box::pin(self.auth_read(|backend| {
            let schema = migrate::schema_version(backend)?;
            quadratique_core::store::transfer::verify_backend(backend, schema)
        }))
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
    fn with_backend<T, E>(&self, work: impl FnOnce(&dyn SqlBackend) -> Result<T, E>) -> Result<T, E>
    where
        E: From<StoreError>,
    {
        let idle = self.idle.lock().ok().and_then(|mut idle| idle.pop());
        let backend = match idle {
            Some(backend) => backend,
            None => engine::RusqliteBackend::open_reader(&self.path)?,
        };
        backend.execute_batch("BEGIN").map_err(E::from)?;
        let outcome = work(&backend);
        let closed = backend.execute_batch("COMMIT").is_ok();
        if closed && let Ok(mut idle) = self.idle.lock() {
            idle.push(backend);
        }
        outcome
    }

    fn read<T, E, F>(&self, as_of: &AsOf, work: F) -> Result<T, E>
    where
        E: From<StoreError>,
        F: for<'c> FnOnce(&View<'c>) -> Result<T, E>,
    {
        self.with_backend(|backend| {
            View::resolve(
                backend,
                Some(&self.readiness),
                self.current_schema,
                &self.migrations,
                as_of,
            )
            .map_err(E::from)
            .and_then(|view| work(&view))
        })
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
                    Ok(snapshot::read_snapshot_at_or_before(
                        view.backend(),
                        seq,
                        view.current_schema(),
                        view.migrations(),
                    )?
                    .map(|(_, snap)| snap))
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
                    snapshot::read_stored_events(view.backend(), from_exclusive, to_inclusive)
                })
            })
            .await
            .map_err(|_| StoreError::Closed)?
        })
    }
}
