use super::clock::Clock;
use super::engine::{Cells, query_one};
use super::error::StoreError;
use super::index;
use super::message::{Message, committer};
use super::migrate::{self, Migration, Version, schema_version};
use super::tx::Tx;
use super::types::{Author, Call, Commit, Written};
use super::view::View;
use doltlite::{Connection, Value};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use tokio::sync::{broadcast, mpsc};

pub(crate) type Job = Box<dyn FnOnce(&mut Writer) + Send>;
pub(crate) type Held = std::sync::Arc<dyn Send + Sync>;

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

pub(crate) struct Writer {
    connection: Connection,
    clock: Clock,
    between_jobs: BetweenJobs,
    commits: broadcast::Sender<Commit>,
    commits_since_collection: u32,
    collect_every: u32,
    #[cfg(test)]
    fail_next_index: bool,
    #[cfg(test)]
    pause_after_seal: Option<Pause>,
    #[cfg(test)]
    next_commit_at: Option<String>,
    held: Vec<Held>,
}

#[cfg(test)]
pub(crate) struct Pause {
    pub(crate) sealed: std::sync::mpsc::Sender<()>,
    pub(crate) resume: std::sync::mpsc::Receiver<()>,
}

enum BetweenJobs {
    Settled,
    Unreconciled,
}

struct Durable {
    parent: String,
    hash: String,
}

/// doltlite only appends chunks to the store's file: every commit leaves the chunks of the working state it
/// replaced, and of the tables in `dolt_ignore`, which change on every commit without being versioned. `dolt_gc`
/// rewrites the file with only the chunks a branch reaches, which keeps every commit. On a real store a commit leaves
/// about 40 kB of garbage and a collection takes about a second, so collecting after this many commits keeps the
/// garbage near 10 MB and costs the writer a few milliseconds a commit. Commits are what make garbage, so a store
/// that nobody writes is never collected for nothing.
const COLLECT_EVERY: u32 = 256;

const STORE_ACTOR: &str = r#"{"harness":"quadratique","kind":"agent","name":"quadratique"}"#;

impl Writer {
    pub(crate) fn start(
        connection: Connection,
        commits: broadcast::Sender<Commit>,
        path: &Path,
        migrations: &[Migration],
    ) -> Result<Jobs, StoreError> {
        let mut writer = Writer {
            connection,
            clock: Clock::default(),
            between_jobs: BetweenJobs::Settled,
            commits,
            commits_since_collection: 0,
            collect_every: COLLECT_EVERY,
            #[cfg(test)]
            fail_next_index: false,
            #[cfg(test)]
            pause_after_seal: None,
            #[cfg(test)]
            next_commit_at: None,
            held: Vec::new(),
        };
        writer.prepare(path, migrations)?;
        let (jobs, mut queue) = mpsc::unbounded_channel::<Job>();
        let thread = std::thread::Builder::new()
            .name("quadratique-store-writer".into())
            .spawn(move || {
                while let Some(job) = queue.blocking_recv() {
                    let served = catch_unwind(AssertUnwindSafe(|| job(&mut writer)));
                    if served.is_err() {
                        writer.rollback();
                        writer.between_jobs = BetweenJobs::Unreconciled;
                    }
                    if writer.commits_since_collection >= writer.collect_every {
                        writer.collect();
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

    fn prepare(&mut self, path: &Path, migrations: &[Migration]) -> Result<(), StoreError> {
        let found = schema_version(&self.connection)?;
        match migrate::compare(found, migrations) {
            Version::Current => {}
            Version::Behind(version) => {
                if self.has_commit_index()? {
                    self.between_jobs = BetweenJobs::Unreconciled;
                    self.reconcile()?;
                    self.clock = Clock::after(index::last_at(&self.connection)?.as_deref());
                }
                for (version, migration) in migrate::numbered(migrations).skip(version) {
                    self.migrate(version, migration)?;
                }
            }
            Version::Ahead(found) => {
                return Err(StoreError::NewerStore {
                    path: path.to_path_buf(),
                    found,
                    known: migrations.len() as i64,
                });
            }
        }
        self.between_jobs = BetweenJobs::Unreconciled;
        self.reconcile()?;
        self.clock = Clock::after(index::last_at(&self.connection)?.as_deref());
        self.collect();
        Ok(())
    }

    /// Runs between jobs, outside any transaction: `dolt_gc` refuses to run inside one. A collection that fails
    /// loses nothing, it only leaves the garbage until the next one.
    fn collect(&mut self) {
        if let Err(error) = self.collect_garbage() {
            eprintln!("quadratique server: could not collect the store's garbage: {error}");
        }
    }

    pub(crate) fn collect_garbage(&mut self) -> Result<String, StoreError> {
        self.commits_since_collection = 0;
        let row = query_one(&self.connection, "SELECT dolt_gc()", &[])?;
        Ok(row.map(|row| Cells(&row).text(0)).unwrap_or_default())
    }

    fn has_commit_index(&self) -> Result<bool, StoreError> {
        Ok(query_one(
            &self.connection,
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'commit_index'",
            &[],
        )?
        .is_some())
    }

    fn migrate(&mut self, version: usize, migration: &Migration) -> Result<(), StoreError> {
        let call = Call::new(Author::new(STORE_ACTOR)?, "store.migrate")
            .reason(format!("schema version {version}: {}", migration.name));
        self.write(&call, |tx: &mut Tx<'_>| {
            tx.connection.execute_batch(migration.sql)?;
            if version == 7 {
                backfill_hot_columns(tx)?;
            }
            tx.connection
                .execute_batch(&format!("PRAGMA user_version = {version}"))
                .map_err(StoreError::from)
        })?;
        Ok(())
    }

    fn reconcile(&mut self) -> Result<Vec<Commit>, StoreError> {
        if let BetweenJobs::Settled = self.between_jobs {
            return Ok(Vec::new());
        }
        let recovered = index::catch_up(&self.connection)?
            .into_iter()
            .map(|recorded| {
                let message = Message::decode(&recorded.message)?;
                let (issues, projects) = recorded.subjects.display(&self.connection)?;
                Ok(Commit {
                    seq: recorded.seq,
                    hash: recorded.hash,
                    at: message.at,
                    author: message.actor,
                    operation: message.operation,
                    reason: message.reason,
                    branch: message.branch,
                    worktree: message.worktree,
                    issues,
                    projects,
                    delta: recorded.delta,
                })
            })
            .collect::<Result<Vec<_>, StoreError>>()?;
        self.between_jobs = BetweenJobs::Settled;
        for commit in &recovered {
            self.publish(commit);
        }
        Ok(recovered)
    }

    pub(crate) fn write<T, E, F>(&mut self, call: &Call, work: F) -> Result<Written<T>, E>
    where
        E: From<StoreError>,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, E>,
    {
        self.reconcile()?;
        let at = self.commit_time();
        self.connection
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(StoreError::from)?;
        let (value, reason) = match self.run(&at, work) {
            Ok(ran) => ran,
            Err(error) => {
                self.rollback();
                return Err(error);
            }
        };
        let decided;
        let call = match reason {
            Some(reason) => {
                decided = Call {
                    reason: Some(reason),
                    ..call.clone()
                };
                &decided
            }
            None => call,
        };
        let message = Message::of(call, &at).encode();
        let durable = match self.seal(call, &message) {
            Ok(Some(durable)) => durable,
            Ok(None) => {
                return Ok(Written {
                    value,
                    commit: None,
                });
            }
            Err(error) => {
                self.rollback();
                return Err(error.into());
            }
        };
        self.commits_since_collection += 1;
        #[cfg(test)]
        if let Some(pause) = self.pause_after_seal.take() {
            let _ = pause.sealed.send(());
            let _ = pause
                .resume
                .recv_timeout(std::time::Duration::from_secs(60));
        }
        let commit = match self.index(call, &at, &message, &durable) {
            Ok(commit) => {
                self.publish(&commit);
                commit
            }
            Err(_) => {
                self.rollback();
                self.between_jobs = BetweenJobs::Unreconciled;
                self.reconcile()?
                    .into_iter()
                    .find(|commit| commit.hash == durable.hash)
                    .ok_or_else(|| {
                        StoreError::Engine(format!(
                            "the commit {} is durable but the index lacks it",
                            durable.hash
                        ))
                    })?
            }
        };
        Ok(Written {
            value,
            commit: Some(commit),
        })
    }

    fn commit_time(&mut self) -> String {
        #[cfg(test)]
        if let Some(at) = self.next_commit_at.take() {
            return at;
        }
        self.clock.next()
    }

    fn run<T, E, F>(&self, at: &str, work: F) -> Result<(T, Option<String>), E>
    where
        E: From<StoreError>,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, E>,
    {
        let next_seq = self.next_seq()?;
        let mut tx = Tx::new(View::now(&self.connection), at.to_owned(), next_seq);
        let value = work(&mut tx)?;
        let reason = tx.finish()?;
        Ok((value, reason))
    }

    fn next_seq(&self) -> Result<i64, StoreError> {
        if !self.has_commit_index()? {
            return Ok(1);
        }
        Ok(query_one(
            &self.connection,
            "SELECT coalesce(max(seq), 0) + 1 FROM commit_index",
            &[],
        )?
        .map(|row| Cells(&row).int(0))
        .unwrap_or(1))
    }

    fn seal(&mut self, call: &Call, message: &str) -> Result<Option<Durable>, StoreError> {
        if !self.dirty()? {
            self.connection.execute_batch("COMMIT")?;
            return Ok(None);
        }
        let parent = index::head(&self.connection)?;
        let row = query_one(
            &self.connection,
            "SELECT dolt_commit('-Am', ?, '--author', ?)",
            &[message.into(), Value::from(committer(call.author.name()))],
        )?
        .ok_or_else(|| StoreError::Engine("dolt_commit returned no hash".into()))?;
        Ok(Some(Durable {
            parent,
            hash: Cells(&row).text(0),
        }))
    }

    fn index(
        &mut self,
        call: &Call,
        at: &str,
        message: &str,
        durable: &Durable,
    ) -> Result<Commit, StoreError> {
        #[cfg(test)]
        if std::mem::take(&mut self.fail_next_index) {
            return Err(StoreError::Engine("the index step fails once".into()));
        }
        let first =
            query_one(&self.connection, "SELECT 1 FROM commit_index LIMIT 1", &[])?.is_none();
        let outcome = index::record_commit(
            &self.connection,
            first,
            &index::CommitMeta {
                parent: &durable.parent,
                hash: &durable.hash,
                message,
                at,
                operation: &call.operation,
                reason: call.reason.as_deref(),
            },
        )?;
        let (issues, projects) = outcome.subjects.display(&self.connection)?;
        self.connection.execute_batch("COMMIT")?;
        Ok(Commit {
            seq: outcome.seq,
            hash: durable.hash.clone(),
            at: at.to_owned(),
            author: call.author.record().to_owned(),
            operation: call.operation.clone(),
            reason: call.reason.clone(),
            branch: call.branch.clone(),
            worktree: call.worktree.clone(),
            issues,
            projects,
            delta: outcome.delta,
        })
    }

    fn publish(&self, commit: &Commit) {
        let _ = self.commits.send(commit.clone());
    }

    fn dirty(&self) -> Result<bool, StoreError> {
        Ok(query_one(&self.connection, "SELECT 1 FROM dolt_status LIMIT 1", &[])?.is_some())
    }

    fn rollback(&self) {
        let _ = self.connection.execute_batch("ROLLBACK");
    }
}

fn backfill_hot_columns(tx: &Tx<'_>) -> Result<(), StoreError> {
    for row in tx.rows("SELECT id, key FROM projects", &[])? {
        let cells = Cells(&row);
        let project_id = cells.int(0);
        let key = cells.text(1);
        if let Some(since) = tx.bound_since(&key)? {
            super::engine::execute(
                tx.connection,
                "UPDATE projects SET bound_since = ? WHERE id = ?",
                &[since.into(), project_id.into()],
            )?;
        }
    }
    for row in tx.rows(
        "SELECT i.id, p.key || '-' || i.number FROM issues i JOIN projects p ON p.id = i.project_id",
        &[],
    )? {
        let cells = Cells(&row);
        let issue_id = cells.int(0);
        let display_id = cells.text(1);
        let last_claim = tx.last_claim(&display_id)?;
        let last_landing = tx.last_landing(&display_id)?;
        if last_claim.is_some() || last_landing.is_some() {
            let (branch, claim_seq) = match last_claim {
                Some((branch, seq)) => (Value::from(branch), Value::from(seq)),
                None => (Value::Null, Value::Null),
            };
            let landing_seq = last_landing.map_or(Value::Null, Value::from);
            super::engine::execute(
                tx.connection,
                "UPDATE issues SET last_claim_branch = ?, last_claim_seq = ?, last_landing_seq = ? WHERE id = ?",
                &[branch, claim_seq, landing_seq, issue_id.into()],
            )?;
        }
    }
    Ok(())
}

#[cfg(test)]
impl Writer {
    pub(crate) fn fail_next_index(&mut self) {
        self.fail_next_index = true;
    }

    pub(crate) fn pause_after_next_seal(&mut self, pause: Pause) {
        self.pause_after_seal = Some(pause);
    }

    pub(crate) fn collect_every(&mut self, commits: u32) {
        self.collect_every = commits;
    }

    pub(crate) fn date_next_commit(&mut self, at: jiff::Timestamp) {
        self.next_commit_at = Some(super::clock::format(at));
    }
}
