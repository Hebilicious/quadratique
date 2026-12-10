use std::collections::BTreeSet;
use std::io::{self, BufRead, BufReader, Cursor, Read, Write};
use std::path::PathBuf;

use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use serde::Serialize;

use super::SCHEMA;
use super::backend::{Cells, SqlBackend, in_transaction, read_head_seq};
use super::bundle::{
    BUNDLE_FORMAT, BUNDLE_VERSION, Bundle, BundleEvent, BundleMeta, EventWrite, FullState,
    TARGET_SCHEMA_VERSION, insert_event_with_subjects, read_full_state, write_full_state,
};
use super::commit_id;
use super::delta::compute_from_replay;
use super::error::StoreError;
use super::migrate::{MIGRATIONS, SCHEMA_VERSION, set_schema_version};
use super::snapshot::{
    BoardSnapshot, DEFAULT_SNAPSHOT_EVERY, RETAINED_HOT_SNAPSHOTS, SNAPSHOT_CHUNK_SIZE,
    decode_event_patch, prune_hot_snapshots, read_live_slim_state, read_snapshot,
    replay_forward_range, visit_contiguous_events, write_snapshot,
};

pub const MAX_IMPORT_COMPRESSED_BYTES: usize = 32 * 1024 * 1024;
pub const MAX_IMPORT_UNCOMPRESSED_BYTES: u64 = 128 * 1024 * 1024;

const CLEAR_WORKSPACE_SQL: &str = "
DELETE FROM snapshot_chunks;
DELETE FROM snapshots;
DELETE FROM event_project_subjects;
DELETE FROM event_subjects;
DELETE FROM imported_commits;
DELETE FROM events;
DELETE FROM claim_starts;
DELETE FROM git_work;
DELETE FROM git_upstream;
DELETE FROM git_watch;
DELETE FROM held_merges;
DELETE FROM git_landings;
DELETE FROM imported_relations;
DELETE FROM imported_links;
DELETE FROM sources;
DELETE FROM relations;
DELETE FROM notes;
DELETE FROM issues;
DELETE FROM statuses;
DELETE FROM project_old_keys;
DELETE FROM projects;
DELETE FROM saved_views;
DELETE FROM saved_view_state;
DELETE FROM webhook_deliveries;
";

pub fn is_gzip_bytes(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0x1f, 0x8b])
}

pub fn gzip_bytes(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
    encoder.write_all(bytes)?;
    encoder.finish()
}

pub fn gunzip_limited(bytes: &[u8], max_bytes: u64) -> Result<Vec<u8>, StoreError> {
    let mut limited = LimitedReader {
        inner: GzDecoder::new(Cursor::new(bytes)),
        remaining: max_bytes,
    };
    let mut out = Vec::new();
    limited.read_to_end(&mut out)?;
    Ok(out)
}

struct LimitedReader<R> {
    inner: R,
    remaining: u64,
}

impl<R: Read> Read for LimitedReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.remaining == 0 {
            let mut probe = [0u8; 1];
            if self.inner.read(&mut probe)? == 0 {
                return Ok(0);
            }
            return Err(io::Error::other("bundle exceeds maximum uncompressed size"));
        }
        let max_len = buf.len().min(self.remaining as usize);
        let read = self.inner.read(&mut buf[..max_len])?;
        self.remaining -= read as u64;
        Ok(read)
    }
}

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

pub fn export_backend<W: Write>(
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

pub fn export_backend_bytes(
    backend: &dyn SqlBackend,
    found_schema: i64,
    gzip: bool,
) -> Result<(Vec<u8>, ExportReport), StoreError> {
    if gzip {
        let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
        let report = export_backend(backend, found_schema, &mut encoder)?;
        let bytes = encoder.finish()?;
        Ok((bytes, report))
    } else {
        let mut bytes = Vec::new();
        let report = export_backend(backend, found_schema, &mut bytes)?;
        Ok((bytes, report))
    }
}

pub fn export_summary_from_jsonl<R: BufRead>(reader: R) -> Result<ExportReport, StoreError> {
    let (meta, state, _) = Bundle::read_header(reader)?;
    Ok(ExportReport {
        schema_version: meta.schema_version,
        event_count: meta.event_count,
        project_count: state.projects.len(),
        issue_count: state.issues.len(),
        head_commit_id: meta.head_commit_id,
    })
}

pub fn prepare_import<R: BufRead>(reader: R) -> Result<Bundle, StoreError> {
    let mut bundle = Bundle::read_jsonl(reader)?;
    validate_and_normalize_bundle(&mut bundle)?;
    Ok(bundle)
}

pub fn prepare_import_bytes(bytes: &[u8], gzip: bool) -> Result<Bundle, StoreError> {
    if gzip || is_gzip_bytes(bytes) {
        let decoder = GzDecoder::new(Cursor::new(bytes));
        let limited = LimitedReader {
            inner: decoder,
            remaining: MAX_IMPORT_UNCOMPRESSED_BYTES,
        };
        prepare_import(BufReader::new(limited))
    } else {
        if (bytes.len() as u64) > MAX_IMPORT_UNCOMPRESSED_BYTES {
            return Err(StoreError::Bundle(
                "bundle exceeds maximum uncompressed size".to_owned(),
            ));
        }
        prepare_import(BufReader::new(Cursor::new(bytes)))
    }
}

fn write_bundle_contents(tx: &dyn SqlBackend, bundle: &Bundle) -> Result<(), StoreError> {
    tx.execute_batch(SCHEMA)?;
    set_schema_version(tx, TARGET_SCHEMA_VERSION)?;
    write_full_state(tx, &bundle.state)?;
    write_bundle_events(tx, &bundle.events)?;
    Ok(())
}

fn import_report_from_bundle(bundle: &Bundle) -> ImportReport {
    ImportReport {
        source_engine: bundle.meta.source_engine.clone(),
        source_schema_version: bundle.meta.source_schema_version,
        schema_version: TARGET_SCHEMA_VERSION,
        event_count: bundle.events.len(),
        project_count: bundle.state.projects.len(),
        issue_count: bundle.state.issues.len(),
        head_commit_id: bundle.meta.head_commit_id.clone(),
    }
}

pub fn import_into_backend(
    backend: &dyn SqlBackend,
    bundle: &Bundle,
) -> Result<ImportReport, StoreError> {
    in_transaction(backend, |tx| write_bundle_contents(tx, bundle))?;
    Ok(import_report_from_bundle(bundle))
}

pub fn replace_backend_with_bundle(
    backend: &dyn SqlBackend,
    bundle: &Bundle,
    force: bool,
) -> Result<ImportReport, StoreError> {
    in_transaction(backend, |tx| -> Result<(), StoreError> {
        if !force {
            let has_events = read_head_seq(tx)? > 0;
            let has_projects = tx
                .query_one("SELECT 1 FROM projects LIMIT 1", &[])?
                .is_some();
            if has_events || has_projects {
                return Err(StoreError::StoreExists(PathBuf::from("workspace")));
            }
        }
        tx.execute_batch(CLEAR_WORKSPACE_SQL)?;
        write_bundle_contents(tx, bundle)
    })?;

    Ok(import_report_from_bundle(bundle))
}

pub fn verify_backend(backend: &dyn SqlBackend, schema: i64) -> Result<VerifyReport, StoreError> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gunzip_limited_allows_within_cap_and_rejects_oversized_payload() {
        let payload = vec![b'a'; 1024];
        let gz = gzip_bytes(&payload).expect("compress payload");
        assert!(is_gzip_bytes(&gz));

        let round_trip = gunzip_limited(&gz, 1024).expect("within exact limit");
        assert_eq!(round_trip, payload);

        let err = gunzip_limited(&gz, 1023).expect_err("must reject payload exceeding cap");
        assert!(
            err.to_string()
                .contains("exceeds maximum uncompressed size"),
            "unexpected error: {err}"
        );
    }
}
