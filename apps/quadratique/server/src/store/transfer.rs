use std::collections::BTreeSet;
use std::fs::File;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde::Serialize;

use super::backend::{Cells, SqlBackend, in_transaction, read_head_seq};
use super::bundle::{
    BUNDLE_FORMAT, BUNDLE_VERSION, Bundle, BundleEvent, BundleMeta, EventWrite, FullState,
    TARGET_SCHEMA_VERSION, insert_event_with_subjects, read_full_state, write_full_state,
};
use super::commit_id;
use super::delta::compute_from_replay;
use super::engine::{
    RusqliteBackend, SCHEMA, database_path, parent_dir, quick_check, refuse_git_work_tree,
};
use super::error::StoreError;
use super::migrate::{MIGRATIONS, SCHEMA_VERSION, schema_version, set_schema_version};
use super::snapshot::{
    BoardSnapshot, DEFAULT_SNAPSHOT_EVERY, RETAINED_HOT_SNAPSHOTS, SNAPSHOT_CHUNK_SIZE,
    decode_event_patch, prune_hot_snapshots, read_live_slim_state, read_snapshot,
    replay_forward_range, visit_contiguous_events, write_snapshot,
};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ExportReport {
    pub schema_version: i64,
    pub event_count: usize,
    pub project_count: usize,
    pub issue_count: usize,
    pub head_commit_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImportReport {
    pub source_engine: String,
    pub source_schema_version: i64,
    pub schema_version: i64,
    pub event_count: usize,
    pub project_count: usize,
    pub issue_count: usize,
    pub head_commit_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VerifyReport {
    pub schema_version: i64,
    pub event_count: usize,
    pub min_seq: i64,
    pub head_seq: i64,
    pub full_replay_verified: bool,
    pub snapshot_tail_verified: bool,
}

struct TempFileGuard(Option<PathBuf>);

impl TempFileGuard {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

fn remove_sqlite_sidecars(path: &Path) {
    let base = path.display();
    for suffix in ["-journal", "-wal", "-shm"] {
        let _ = std::fs::remove_file(format!("{base}{suffix}"));
    }
}

impl Drop for TempFileGuard {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = std::fs::remove_file(path);
            remove_sqlite_sidecars(path);
        }
    }
}

fn open_checked_reader(
    path: &Path,
    run_quick_check: bool,
) -> Result<(RusqliteBackend, i64), StoreError> {
    refuse_git_work_tree(parent_dir(path))?;
    let backend = RusqliteBackend::open_reader(path)?;
    if run_quick_check {
        quick_check(path, &backend)?;
    }
    let schema = schema_version(&backend)?;
    if schema > SCHEMA_VERSION {
        return Err(StoreError::NewerStore {
            path: path.to_path_buf(),
            found: schema,
            known: SCHEMA_VERSION,
        });
    }
    if schema < 1 {
        return Err(StoreError::Damaged {
            path: path.to_path_buf(),
            reason: format!("invalid schema_version {schema}"),
        });
    }
    Ok((backend, schema))
}

pub fn export_store<W: Write>(path: &Path, writer: W) -> Result<ExportReport, StoreError> {
    let (backend, found_schema) = open_checked_reader(path, false)?;
    backend.execute_batch("BEGIN")?;
    let result = export_locked(&backend, found_schema, writer);
    let _ = backend.execute_batch("COMMIT");
    result
}

fn export_locked<W: Write>(
    backend: &dyn SqlBackend,
    found_schema: i64,
    writer: W,
) -> Result<ExportReport, StoreError> {
    let head_seq = read_head_seq(backend)?;

    let state = read_full_state(backend, head_seq, TARGET_SCHEMA_VERSION)?;
    let events = read_all_bundle_events(backend, head_seq)?;
    let head_commit_id = events.last().map(|event| event.commit_id.clone());

    let meta = BundleMeta {
        format: BUNDLE_FORMAT.to_owned(),
        version: BUNDLE_VERSION,
        schema_version: TARGET_SCHEMA_VERSION,
        source_engine: "sqlite".to_owned(),
        source_schema_version: found_schema,
        event_count: events.len(),
        head_commit_id: head_commit_id.clone(),
    };
    let project_count = state.projects.len();
    let issue_count = state.issues.len();
    let bundle = Bundle {
        meta,
        state,
        events,
    };
    bundle.write_jsonl(writer)?;

    Ok(ExportReport {
        schema_version: TARGET_SCHEMA_VERSION,
        event_count: bundle.events.len(),
        project_count,
        issue_count,
        head_commit_id,
    })
}

pub fn import_store<R: BufRead>(
    reader: R,
    target_path: &Path,
    force: bool,
) -> Result<ImportReport, StoreError> {
    let target = database_path(target_path)?;
    if target.exists() && !force {
        return Err(StoreError::StoreExists(target));
    }

    let mut bundle = Bundle::read_jsonl(reader)?;
    validate_and_normalize_bundle(&mut bundle)?;

    let seq_id = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("workspace.sqlite");
    let tmp_path =
        target.with_file_name(format!("{file_name}.tmp.{}.{seq_id}", std::process::id()));
    let mut guard = TempFileGuard::new(tmp_path.clone());

    {
        let backend = RusqliteBackend::open_writer(&tmp_path)?;
        in_transaction(&backend, |tx| -> Result<(), StoreError> {
            tx.execute_batch(SCHEMA)?;
            set_schema_version(tx, TARGET_SCHEMA_VERSION)?;
            write_full_state(tx, &bundle.state)?;
            write_bundle_events(tx, &bundle.events)?;
            Ok(())
        })?;
    }

    File::open(&tmp_path)?.sync_all()?;
    remove_sqlite_sidecars(&target);
    std::fs::rename(&tmp_path, &target)?;
    remove_sqlite_sidecars(&target);
    guard.disarm();

    Ok(ImportReport {
        source_engine: bundle.meta.source_engine,
        source_schema_version: bundle.meta.source_schema_version,
        schema_version: TARGET_SCHEMA_VERSION,
        event_count: bundle.events.len(),
        project_count: bundle.state.projects.len(),
        issue_count: bundle.state.issues.len(),
        head_commit_id: bundle.meta.head_commit_id,
    })
}

pub fn verify_store(path: &Path) -> Result<VerifyReport, StoreError> {
    let (backend, schema) = open_checked_reader(path, true)?;
    backend.execute_batch("BEGIN")?;
    let outcome = verify_locked(&backend, schema);
    let _ = backend.execute_batch("COMMIT");
    outcome
}

fn verify_locked(backend: &dyn SqlBackend, schema: i64) -> Result<VerifyReport, StoreError> {
    let counts = backend
        .query_one(
            "SELECT count(*), coalesce(min(seq), 0), coalesce(max(seq), 0) FROM events",
            &[],
        )?
        .ok_or_else(|| StoreError::Corrupt("failed to read event bounds".to_owned()))?;
    let cells = Cells(&counts);
    let event_count = cells.int(0) as usize;
    let min_seq = cells.int(1);
    let head_seq = cells.int(2);

    if head_seq == 0 && event_count != 0 {
        return Err(StoreError::Corrupt(
            "events table has invalid sequence numbers".to_owned(),
        ));
    }

    let live_slim = read_live_slim_state(backend)?;
    if head_seq > 0 {
        let tail = if let Some(row) =
            backend.query_one("SELECT seq FROM snapshots ORDER BY seq DESC LIMIT 1", &[])?
        {
            let snap_seq = Cells(&row).int(0);
            if snap_seq > head_seq {
                return Err(StoreError::Corrupt(format!(
                    "snapshot seq {snap_seq} exceeds head seq {head_seq}"
                )));
            }
            let mut snap = read_snapshot(backend, snap_seq, SCHEMA_VERSION, MIGRATIONS)?
                .ok_or_else(|| StoreError::Corrupt(format!("missing snapshot {snap_seq}")))?;
            replay_forward_range(
                backend,
                &mut snap,
                snap_seq,
                head_seq,
                SCHEMA_VERSION,
                MIGRATIONS,
            )?;
            snap
        } else {
            let mut snap = BoardSnapshot::empty(SCHEMA_VERSION);
            replay_forward_range(backend, &mut snap, 0, head_seq, SCHEMA_VERSION, MIGRATIONS)?;
            snap
        };
        if tail.seq != live_slim.seq || tail != live_slim {
            return Err(StoreError::Corrupt(
                "replayed snapshot state disagrees with live tables".to_owned(),
            ));
        }
    }

    let mut full_replay_verified = false;
    if head_seq == 0 || min_seq == 1 {
        let live_full = read_full_state(backend, head_seq, SCHEMA_VERSION)?;
        let mut replayed = FullState {
            schema_version: SCHEMA_VERSION,
            ..FullState::default()
        };
        replay_forward_range(
            backend,
            &mut replayed,
            0,
            head_seq,
            SCHEMA_VERSION,
            MIGRATIONS,
        )?;
        if replayed != live_full {
            return Err(StoreError::Corrupt(
                "full event replay from seq 0 disagrees with live tables".to_owned(),
            ));
        }
        full_replay_verified = true;
    }

    Ok(VerifyReport {
        schema_version: schema,
        event_count,
        min_seq,
        head_seq,
        full_replay_verified,
        snapshot_tail_verified: true,
    })
}

fn read_all_bundle_events(
    backend: &dyn SqlBackend,
    head_seq: i64,
) -> Result<Vec<BundleEvent>, StoreError> {
    let mut events = Vec::new();
    visit_contiguous_events(
        backend,
        "commit_id, schema_version, at, author, operation, reason, branch, worktree, patch",
        0,
        head_seq,
        |seq, c| {
            let event_schema = c.int(2);
            let patch =
                decode_event_patch(&c.text(9), event_schema, TARGET_SCHEMA_VERSION, MIGRATIONS)?;
            events.push(BundleEvent {
                seq,
                commit_id: c.text(1),
                schema_version: TARGET_SCHEMA_VERSION,
                at: c.text(3),
                author: c.text(4),
                operation: c.text(5),
                reason: c.opt_text(6),
                branch: c.opt_text(7),
                worktree: c.opt_text(8),
                patch,
            });
            Ok(())
        },
    )?;
    Ok(events)
}

fn validate_and_normalize_bundle(bundle: &mut Bundle) -> Result<(), StoreError> {
    if bundle.meta.schema_version != TARGET_SCHEMA_VERSION {
        return Err(StoreError::Bundle(format!(
            "unsupported bundle schema_version {}, expected {TARGET_SCHEMA_VERSION}",
            bundle.meta.schema_version
        )));
    }
    if bundle.state.schema_version != TARGET_SCHEMA_VERSION {
        return Err(StoreError::Bundle(format!(
            "unsupported bundle state schema_version {}, expected {TARGET_SCHEMA_VERSION}",
            bundle.state.schema_version
        )));
    }
    if bundle.state.seq != bundle.events.len() as i64 {
        return Err(StoreError::Bundle(format!(
            "bundle state seq ({}) does not match event count ({})",
            bundle.state.seq,
            bundle.events.len()
        )));
    }
    let expected_head = bundle.events.last().map(|event| event.commit_id.clone());
    if bundle.meta.head_commit_id != expected_head {
        return Err(StoreError::Bundle(format!(
            "meta head_commit_id ({:?}) does not match last event ({expected_head:?})",
            bundle.meta.head_commit_id
        )));
    }

    let mut replayed = FullState::default();
    for event in &mut bundle.events {
        if event.schema_version != TARGET_SCHEMA_VERSION {
            return Err(StoreError::Bundle(format!(
                "event {} has schema_version {}, expected {TARGET_SCHEMA_VERSION}",
                event.seq, event.schema_version
            )));
        }
        event.at = super::clock::parse(&event.at)
            .map_err(|error| StoreError::Bundle(format!("event {}: {error}", event.seq)))?;
        replayed.apply_forward(&event.patch)?;
    }
    if replayed != bundle.state {
        return Err(StoreError::Bundle(
            "replaying bundle events from empty state does not match bundle state".to_owned(),
        ));
    }
    Ok(())
}

fn write_bundle_events(backend: &dyn SqlBackend, events: &[BundleEvent]) -> Result<(), StoreError> {
    let mut snap = BoardSnapshot::empty(TARGET_SCHEMA_VERSION);
    let mut seen_commits = BTreeSet::new();

    for event in events {
        if event.commit_id.is_empty() || !seen_commits.insert(event.commit_id.clone()) {
            return Err(StoreError::Bundle(format!(
                "duplicate or empty commit_id {:?} at seq {}",
                event.commit_id, event.seq
            )));
        }

        let delta = compute_from_replay(&event.patch, &mut snap, &event.operation)?;
        snap.seq = event.seq;

        let patch_json = serde_json::to_string(&event.patch)
            .map_err(|error| StoreError::Corrupt(error.to_string()))?;
        let delta_json = if event.operation == "schema.migrated" {
            String::new()
        } else {
            serde_json::to_string(&delta).map_err(|error| StoreError::Corrupt(error.to_string()))?
        };
        let (subject_issues, subject_projects) = event.patch.subjects();

        insert_event_with_subjects(
            backend,
            &EventWrite {
                seq: event.seq,
                commit_id: &event.commit_id,
                schema_version: TARGET_SCHEMA_VERSION,
                at: &event.at,
                author: &event.author,
                operation: &event.operation,
                reason: event.reason.as_deref(),
                branch: event.branch.as_deref(),
                worktree: event.worktree.as_deref(),
                patch_json: &patch_json,
                delta_json: &delta_json,
                subject_issues: &subject_issues,
                subject_projects: &subject_projects,
            },
        )?;

        if !commit_id::is_native_for_seq(&event.commit_id, event.seq) {
            backend.execute(
                "INSERT INTO imported_commits (commit_id, seq) VALUES (?, ?)",
                &[event.commit_id.as_str().into(), event.seq.into()],
            )?;
        }

        if event.seq % DEFAULT_SNAPSHOT_EVERY == 0 {
            write_snapshot(backend, &snap, SNAPSHOT_CHUNK_SIZE)?;
            prune_hot_snapshots(backend, RETAINED_HOT_SNAPSHOTS)?;
        }
    }
    Ok(())
}
