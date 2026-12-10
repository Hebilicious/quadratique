use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::{Arc, RwLock};

use quadratique_core::store::{
    Bundle, Call, Commit, ImportReport, StoreCore, StoreError, Tx, WriteWork, Written,
};
use tokio::sync::{broadcast, mpsc};

use super::backend::SqlBackend;
use super::engine::RusqliteBackend;
use super::migrate::Migration;
use super::readiness::ReadinessGraph;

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
    core: StoreCore<RusqliteBackend>,
    commits: Arc<CommitStream>,
    held: Vec<Held>,
    #[cfg(test)]
    pause_before_commit: Option<Pause>,
}

pub(crate) type SharedReadiness = Arc<RwLock<Option<ReadinessGraph>>>;

impl Writer {
    pub(crate) fn start(
        backend: RusqliteBackend,
        commits: Arc<CommitStream>,
        path: &Path,
        migrations: &[Migration],
    ) -> Result<(Jobs, SharedReadiness), StoreError> {
        let core = StoreCore::open(backend, path, migrations)?;
        commits.set_initial(core.hydrated_seq());
        let readiness = Arc::clone(core.readiness());
        let mut writer = Writer {
            core,
            commits,
            held: Vec::new(),
            #[cfg(test)]
            pause_before_commit: None,
        };
        let (jobs, mut queue) = mpsc::unbounded_channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("quadratique-store-writer".into())
            .spawn(move || {
                while let Some(job) = queue.blocking_recv() {
                    let served = catch_unwind(AssertUnwindSafe(|| job(&mut writer)));
                    if served.is_err() {
                        writer.core.rehydrate_readiness();
                    }
                }
            })?;
        Ok((
            Jobs {
                queue: jobs,
                _thread: Joined(Some(thread)),
            },
            readiness,
        ))
    }

    pub(crate) fn hold(&mut self, held: Held) {
        self.held.push(held);
    }

    fn take_pause(&mut self) -> impl FnOnce() + use<> {
        #[cfg(test)]
        let pause = self.pause_before_commit.take();
        move || {
            #[cfg(test)]
            if let Some(pause) = pause {
                let _ = pause.paused.send(());
                let _ = pause.resume.recv();
            }
        }
    }

    pub(crate) fn write<T, E, F>(&mut self, call: &Call, work: F) -> Result<Written<T>, E>
    where
        E: From<StoreError>,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, E>,
    {
        let pause = self.take_pause();
        let written = self.core.write_with_hook(call, work, pause)?;
        if let Some(commit) = &written.commit {
            self.commits.publish(commit.clone());
        }
        Ok(written)
    }

    pub(crate) fn write_erased(
        &mut self,
        call: &Call,
        work: WriteWork,
    ) -> Result<Option<Commit>, StoreError> {
        let pause = self.take_pause();
        let commit = self.core.write_erased_with_hook(call, work, pause)?;
        if let Some(commit) = &commit {
            self.commits.publish(commit.clone());
        }
        Ok(commit)
    }

    pub(crate) fn with_backend<T>(&mut self, work: impl FnOnce(&dyn SqlBackend) -> T) -> T {
        work(self.core.backend())
    }

    pub(crate) fn import_bundle(
        &mut self,
        bundle: &Bundle,
        force: bool,
    ) -> Result<ImportReport, StoreError> {
        let report = self.core.import_bundle(bundle, force)?;
        self.commits.set_initial(self.core.hydrated_seq());
        Ok(report)
    }

    #[cfg(test)]
    pub(crate) fn clear_delta_at(&mut self, seq: i64) -> Result<(), StoreError> {
        self.core.clear_delta_at(seq)
    }

    #[cfg(test)]
    pub(crate) fn set_snapshot_every(&mut self, commits: i64) {
        self.core.set_snapshot_every(commits);
    }

    #[cfg(test)]
    pub(crate) fn pause_before_next_commit(&mut self, pause: Pause) {
        self.pause_before_commit = Some(pause);
    }

    #[cfg(test)]
    pub(crate) fn date_next_commit(&mut self, at: jiff::Timestamp) {
        self.core.date_next_commit(at);
    }
}
