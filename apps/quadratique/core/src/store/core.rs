use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};

use super::backend::{Cells, SqlBackend, TxControl, in_transaction, read_head_seq};
use super::bundle::{Bundle, EventWrite, insert_event_with_subjects};
use super::clock::Clock;
use super::commit_id;
use super::error::StoreError;
use super::migrate::{self, Migration, Version, schema_version};
use super::readiness::ReadinessGraph;
use super::snapshot::{
    DEFAULT_SNAPSHOT_EVERY, RETAINED_HOT_SNAPSHOTS, SNAPSHOT_CHUNK_SIZE, prune_hot_snapshots,
    read_live_slim_state, write_snapshot,
};
use super::transfer::{
    ExportReport, ImportReport, VerifyReport, export_backend_bytes_with,
    replace_backend_with_bundle_using, verify_backend_with,
};
use super::tx::Tx;
use super::types::{AsOf, Call, Commit, Written};
use super::view::View;

const STORE_ACTOR: &str = r#"{"harness":"quadratique","kind":"agent","name":"quadratique"}"#;

enum ErasedAbort {
    Store(StoreError),
    Canceled,
}

impl From<StoreError> for ErasedAbort {
    fn from(error: StoreError) -> Self {
        Self::Store(error)
    }
}

pub struct StoreCore<B> {
    backend: B,
    readiness: Arc<RwLock<Option<ReadinessGraph>>>,
    clock: Clock,
    current_schema: i64,
    migrations: Vec<Migration>,
    snapshot_every: i64,
    next_commit_at: Option<String>,
}

impl<B: SqlBackend> StoreCore<B> {
    pub fn open(
        backend: B,
        path_hint: impl Into<PathBuf>,
        migrations: &[Migration],
    ) -> Result<Self, StoreError> {
        let mut core = Self {
            backend,
            readiness: Arc::new(RwLock::new(None)),
            clock: Clock::default(),
            current_schema: migrations.len() as i64,
            migrations: migrations.to_vec(),
            snapshot_every: DEFAULT_SNAPSHOT_EVERY,
            next_commit_at: None,
        };
        core.prepare(&path_hint.into())?;
        Ok(core)
    }

    pub fn backend(&self) -> &B {
        &self.backend
    }

    pub fn readiness(&self) -> &Arc<RwLock<Option<ReadinessGraph>>> {
        &self.readiness
    }

    pub fn hydrated_seq(&self) -> i64 {
        self.readiness
            .read()
            .ok()
            .and_then(|guard| guard.as_ref().map(ReadinessGraph::seq))
            .unwrap_or(0)
    }

    pub fn current_schema(&self) -> i64 {
        self.current_schema
    }

    pub fn migrations(&self) -> &[Migration] {
        &self.migrations
    }

    pub fn rehydrate_readiness(&self) {
        if let Ok(mut guard) = self.readiness.write() {
            *guard = None;
        }
        if let Ok(rehydrated) = ReadinessGraph::hydrate(&self.backend)
            && let Ok(mut guard) = self.readiness.write()
        {
            *guard = Some(rehydrated);
        }
    }

    pub fn rehydrate_after_import(&mut self) -> Result<(), StoreError> {
        let last_at = self
            .backend
            .query_one("SELECT max(at) FROM events", &[])?
            .and_then(|row| Cells(&row).opt_text(0));
        self.clock = Clock::after(last_at.as_deref());
        let hydrated = ReadinessGraph::hydrate(&self.backend)?;
        if let Ok(mut guard) = self.readiness.write() {
            *guard = Some(hydrated);
        }
        Ok(())
    }

    pub fn export_bundle(&self, gzip: bool) -> Result<(Vec<u8>, ExportReport), StoreError> {
        let schema = schema_version(&self.backend)?;
        export_backend_bytes_with(
            &self.backend,
            schema,
            self.current_schema,
            &self.migrations,
            gzip,
        )
    }

    pub fn import_bundle(
        &mut self,
        bundle: &Bundle,
        force: bool,
    ) -> Result<ImportReport, StoreError> {
        let report = replace_backend_with_bundle_using(
            &self.backend,
            bundle,
            force,
            self.current_schema,
            &self.migrations,
        )?;
        self.rehydrate_after_import()?;
        Ok(report)
    }

    pub fn verify(&self) -> Result<VerifyReport, StoreError> {
        let schema = schema_version(&self.backend)?;
        verify_backend_with(&self.backend, schema, self.current_schema, &self.migrations)
    }

    fn prepare(&mut self, path: &Path) -> Result<(), StoreError> {
        let found = schema_version(&self.backend)?;
        match migrate::compare(found, &self.migrations) {
            Version::Current => {}
            Version::Behind(version) => {
                if version == 0 {
                    if self.migrations.is_empty() {
                        return Err(StoreError::Corrupt("no v1 migration defined".into()));
                    }
                    in_transaction(&self.backend, |tx_backend| {
                        for migration in &self.migrations {
                            (migration.apply)(tx_backend)?;
                        }
                        migrate::set_schema_version(tx_backend, self.current_schema)
                    })?;
                } else {
                    let remaining: Vec<Migration> = self.migrations[version..].to_vec();
                    for migration in remaining {
                        self.migrate_step(&migration)?;
                    }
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
        self.rehydrate_after_import()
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
        if let Some(at) = self.next_commit_at.take() {
            return at;
        }
        self.clock.next()
    }

    pub fn write<T, E, F>(&mut self, call: &Call, work: F) -> Result<Written<T>, E>
    where
        E: From<StoreError>,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, E>,
    {
        self.write_with_hook(call, work, || {})
    }

    pub fn write_with_hook<T, E, F, H>(
        &mut self,
        call: &Call,
        work: F,
        before_commit: H,
    ) -> Result<Written<T>, E>
    where
        E: From<StoreError>,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, E>,
        H: FnOnce(),
    {
        let at = self.next_at();
        let schema = self.current_schema;
        let migrations = &self.migrations;
        let snapshot_every = self.snapshot_every;
        let mut work = Some(work);
        let mut hook = Some(before_commit);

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

            if let Some(before_commit) = hook.take() {
                before_commit();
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

    pub fn write_erased_with_hook<F, H>(
        &mut self,
        call: &Call,
        work: F,
        before_commit: H,
    ) -> Result<Option<Commit>, StoreError>
    where
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<TxControl, StoreError>,
        H: FnOnce(),
    {
        let written = self.write_with_hook(
            call,
            |tx| match work(tx) {
                Ok(TxControl::Proceed) => Ok(()),
                Ok(TxControl::Abort) => Err(ErasedAbort::Canceled),
                Err(error) => Err(ErasedAbort::Store(error)),
            },
            before_commit,
        );
        match written {
            Ok(written) => Ok(written.commit),
            Err(ErasedAbort::Canceled) => Ok(None),
            Err(ErasedAbort::Store(error)) => Err(error),
        }
    }

    pub fn read<T, E, F>(&self, as_of: &AsOf, work: F) -> Result<T, E>
    where
        E: From<StoreError>,
        F: for<'c> FnOnce(&View<'c>) -> Result<T, E>,
    {
        let view = View::resolve(
            &self.backend,
            Some(&self.readiness),
            self.current_schema,
            &self.migrations,
            as_of,
        )
        .map_err(E::from)?;
        work(&view)
    }

    pub fn clear_delta_at(&mut self, seq: i64) -> Result<(), StoreError> {
        self.backend.execute(
            "UPDATE events SET changed_delta = '' WHERE seq = ?",
            &[seq.into()],
        )?;
        Ok(())
    }

    pub fn set_snapshot_every(&mut self, commits: i64) {
        self.snapshot_every = commits;
    }

    pub fn date_next_commit(&mut self, at: jiff::Timestamp) {
        self.next_commit_at = Some(super::clock::format(at));
    }
}
