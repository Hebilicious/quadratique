use std::collections::{BTreeMap, BTreeSet};
use std::io::{Read, Write};

use serde::{Deserialize, Serialize};

use super::backend::{Cells, SqlBackend, StoredEvent, read_head_seq};
use super::bundle::{
    GitLandingRow, ImportedLinkRow, IssuePatch, NoteRow, Patch, ProjectRow, RelationRow,
    ReplayState, SavedViewsState, SlimIssue, SourceRow, apply_project_patches, apply_row_deltas,
    apply_set, apply_slim_issue_patches, read_all_projects, read_all_slim_issues, read_held_merges,
    read_relations, read_saved_views_state, read_sources,
};
use super::delta::{BoardSnapshotState, IssueSnapshot};
use super::error::StoreError;
use super::migrate::{self, Migration};
use super::saved_views::{SavedViewList, SavedViewRecord};

pub(crate) const DEFAULT_SNAPSHOT_EVERY: i64 = 500;
pub const RETAINED_HOT_SNAPSHOTS: usize = 4;
pub const REVERSE_PATCH_FAST_PATH_LIMIT: i64 = 16;
pub(crate) const SNAPSHOT_CHUNK_SIZE: usize = 1 << 20;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BoardSnapshot {
    pub seq: i64,
    pub schema_version: i64,
    pub projects: BTreeMap<i64, ProjectRow>,
    pub issues: BTreeMap<i64, SlimIssue>,
    pub relations: BTreeSet<RelationRow>,
    pub sources: BTreeMap<i64, SourceRow>,
    pub imported_relations: BTreeSet<RelationRow>,
    pub held_merges: BTreeSet<i64>,
    pub saved_views: SavedViewsState,
}

impl BoardSnapshot {
    pub(crate) fn empty(schema_version: i64) -> Self {
        Self {
            seq: 0,
            schema_version,
            projects: BTreeMap::new(),
            issues: BTreeMap::new(),
            relations: BTreeSet::new(),
            sources: BTreeMap::new(),
            imported_relations: BTreeSet::new(),
            held_merges: BTreeSet::new(),
            saved_views: SavedViewsState::default(),
        }
    }

    pub(crate) fn to_board_snapshot_state(&self) -> BoardSnapshotState {
        BoardSnapshotState {
            seq: self.seq,
            projects: self
                .projects
                .iter()
                .map(|(&id, row)| (id, row.to_project()))
                .collect(),
            issues: self
                .issues
                .iter()
                .map(|(&id, row)| (id, IssueSnapshot::from(row)))
                .collect(),
            relations: self
                .relations
                .iter()
                .map(|rel| (rel.source_id, rel.kind.clone(), rel.target_id))
                .collect(),
        }
    }

    pub(crate) fn to_saved_view_list(&self) -> SavedViewList {
        SavedViewList {
            revision: self.saved_views.revision,
            views: self
                .saved_views
                .views
                .iter()
                .map(|row| SavedViewRecord {
                    id: row.id.clone(),
                    name: row.name.clone(),
                    project: row
                        .project_id
                        .and_then(|pid| self.projects.get(&pid).map(|p| p.key.clone()))
                        .or_else(|| row.project_key.clone()),
                    filter: row.filter.clone(),
                })
                .collect(),
        }
    }

    pub fn apply_forward(&mut self, patch: &Patch) -> Result<(), StoreError> {
        self.apply_direction(patch, true)?;
        self.seq += 1;
        Ok(())
    }

    pub fn apply_backward(&mut self, patch: &Patch) -> Result<(), StoreError> {
        self.apply_direction(patch, false)?;
        self.seq -= 1;
        Ok(())
    }

    fn apply_direction(&mut self, patch: &Patch, forward: bool) -> Result<(), StoreError> {
        apply_project_patches(&mut self.projects, &patch.projects, forward)?;
        apply_slim_issue_patches(&mut self.issues, &patch.issues, forward)?;
        apply_set(
            &mut self.relations,
            &patch.relations_added,
            &patch.relations_removed,
            forward,
        );
        apply_row_deltas(&mut self.sources, &patch.sources, forward, |source| {
            source.issue_id
        });
        apply_set(
            &mut self.imported_relations,
            &patch.imported_relations_added,
            &patch.imported_relations_removed,
            forward,
        );
        apply_set(
            &mut self.held_merges,
            &patch.held_merges_added,
            &patch.held_merges_removed,
            forward,
        );
        if let Some(diff) = &patch.saved_views {
            self.saved_views = if forward {
                diff.after.clone()
            } else {
                diff.before.clone()
            };
        }
        Ok(())
    }
}

impl ReplayState for BoardSnapshot {
    fn set_seq(&mut self, seq: i64) {
        self.seq = seq;
    }

    fn apply_forward_patch(&mut self, patch: &Patch) -> Result<(), StoreError> {
        self.apply_forward(patch)
    }
}

pub fn read_live_slim_state(backend: &dyn SqlBackend) -> Result<BoardSnapshot, StoreError> {
    let schema_version = migrate::schema_version(backend)?;
    let seq = read_head_seq(backend)?;
    let projects = read_all_projects(backend)?;
    let issues = read_all_slim_issues(backend)?;
    let relations = read_relations(backend, "relations")?;
    let sources = read_sources(backend)?;
    let imported_relations = read_relations(backend, "imported_relations")?;
    let held_merges = read_held_merges(backend)?;
    let saved_views = read_saved_views_state(backend)?;
    Ok(BoardSnapshot {
        seq,
        schema_version,
        projects,
        issues,
        relations,
        sources,
        imported_relations,
        held_merges,
        saved_views,
    })
}

pub(crate) fn compress_snapshot(snapshot: &BoardSnapshot) -> Result<Vec<u8>, StoreError> {
    let json = serde_json::to_vec(snapshot)
        .map_err(|error| StoreError::Corrupt(format!("cannot encode snapshot: {error}")))?;
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::fast());
    encoder.write_all(&json)?;
    Ok(encoder.finish()?)
}

pub(crate) fn decompress_snapshot_value(
    compressed: &[u8],
) -> Result<serde_json::Value, StoreError> {
    let mut decoder = flate2::read::ZlibDecoder::new(compressed);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .map_err(|error| StoreError::Corrupt(format!("cannot decompress snapshot: {error}")))?;
    serde_json::from_slice(&out)
        .map_err(|error| StoreError::Corrupt(format!("cannot decode snapshot: {error}")))
}

pub(crate) fn write_snapshot(
    backend: &dyn SqlBackend,
    snapshot: &BoardSnapshot,
    chunk_size: usize,
) -> Result<(), StoreError> {
    let chunk_size = chunk_size.max(1);
    let compressed = compress_snapshot(snapshot)?;
    let chunks: Vec<&[u8]> = if compressed.is_empty() {
        vec![&compressed]
    } else {
        compressed.chunks(chunk_size).collect()
    };
    backend.execute(
        "INSERT OR REPLACE INTO snapshots (seq, schema_version, chunk_count) VALUES (?, ?, ?)",
        &[
            snapshot.seq.into(),
            snapshot.schema_version.into(),
            (chunks.len() as i64).into(),
        ],
    )?;
    backend.execute(
        "DELETE FROM snapshot_chunks WHERE seq = ?",
        &[snapshot.seq.into()],
    )?;
    for (idx, chunk) in chunks.into_iter().enumerate() {
        backend.execute(
            "INSERT INTO snapshot_chunks (seq, idx, data) VALUES (?, ?, ?)",
            &[snapshot.seq.into(), (idx as i64).into(), chunk.into()],
        )?;
    }
    Ok(())
}

pub fn prune_hot_snapshots(backend: &dyn SqlBackend, keep: usize) -> Result<(), StoreError> {
    let rows = backend.query("SELECT seq FROM snapshots ORDER BY seq DESC", &[])?;
    for row in rows.into_iter().skip(keep) {
        let seq = Cells(&row).int(0);
        backend.execute("DELETE FROM snapshot_chunks WHERE seq = ?", &[seq.into()])?;
        backend.execute("DELETE FROM snapshots WHERE seq = ?", &[seq.into()])?;
    }
    Ok(())
}

pub fn read_snapshot(
    backend: &dyn SqlBackend,
    seq: i64,
    current_schema: i64,
    migrations: &[Migration],
) -> Result<Option<BoardSnapshot>, StoreError> {
    let Some(header) = backend.query_one(
        "SELECT schema_version, chunk_count FROM snapshots WHERE seq = ?",
        &[seq.into()],
    )?
    else {
        return Ok(None);
    };
    let hcells = Cells(&header);
    let expected_schema = hcells.int(0);
    let chunk_count = hcells.int(1);
    let rows = backend.query(
        "SELECT idx, data FROM snapshot_chunks WHERE seq = ? ORDER BY idx ASC",
        &[seq.into()],
    )?;
    if rows.len() as i64 != chunk_count {
        return Err(StoreError::Corrupt(format!(
            "snapshot {seq} expected {chunk_count} chunks, found {}",
            rows.len()
        )));
    }
    let mut joined = Vec::new();
    for (expected_idx, row) in rows.iter().enumerate() {
        let cells = Cells(row);
        if cells.int(0) != expected_idx as i64 {
            return Err(StoreError::Corrupt(format!(
                "snapshot {seq} missing chunk {expected_idx}"
            )));
        }
        let Some(bytes) = cells.opt_blob(1) else {
            return Err(StoreError::Corrupt(format!(
                "snapshot {seq} chunk {expected_idx} is not a blob"
            )));
        };
        joined.extend_from_slice(bytes);
    }
    let value = decompress_snapshot_value(&joined)?;
    if value.get("seq").and_then(|v| v.as_i64()) != Some(seq)
        || value.get("schema_version").and_then(|v| v.as_i64()) != Some(expected_schema)
    {
        return Err(StoreError::Corrupt(format!(
            "snapshot {seq} header mismatch"
        )));
    }
    let snapshot =
        migrate::upcast_snapshot_json(expected_schema, current_schema, value, migrations)?;
    Ok(Some(snapshot))
}

pub(crate) fn has_migration_between(
    backend: &dyn SqlBackend,
    from_exclusive: i64,
    to_inclusive: i64,
) -> Result<bool, StoreError> {
    Ok(backend
        .query_one(
            "SELECT 1 FROM events WHERE seq > ? AND seq <= ? AND operation = 'schema.migrated' LIMIT 1",
            &[from_exclusive.into(), to_inclusive.into()],
        )?
        .is_some())
}

pub(crate) fn has_migration_after(backend: &dyn SqlBackend, seq: i64) -> Result<bool, StoreError> {
    Ok(backend
        .query_one(
            "SELECT 1 FROM events WHERE seq > ? AND operation = 'schema.migrated' LIMIT 1",
            &[seq.into()],
        )?
        .is_some())
}

pub fn read_snapshot_at_or_before(
    backend: &dyn SqlBackend,
    seq: i64,
    current_schema: i64,
    migrations: &[Migration],
) -> Result<Option<(i64, BoardSnapshot)>, StoreError> {
    let Some(row) = backend.query_one(
        "SELECT seq FROM snapshots WHERE seq <= ? ORDER BY seq DESC LIMIT 1",
        &[seq.into()],
    )?
    else {
        return Ok(None);
    };
    let snap_seq = Cells(&row).int(0);
    let snap = read_snapshot(backend, snap_seq, current_schema, migrations)?
        .ok_or_else(|| StoreError::Corrupt(format!("missing snapshot {snap_seq}")))?;
    Ok(Some((snap_seq, snap)))
}

pub fn read_stored_events(
    backend: &dyn SqlBackend,
    from_exclusive: i64,
    to_inclusive: i64,
) -> Result<Vec<StoredEvent>, StoreError> {
    let rows = backend.query(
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
}

pub fn load_snapshot_at(
    backend: &dyn SqlBackend,
    target_seq: i64,
    head_seq: i64,
    current_schema: i64,
    migrations: &[Migration],
) -> Result<BoardSnapshot, StoreError> {
    if target_seq == 0 {
        return Ok(BoardSnapshot::empty(current_schema));
    }
    if target_seq == head_seq {
        return read_live_slim_state(backend);
    }
    if head_seq > target_seq
        && head_seq - target_seq <= REVERSE_PATCH_FAST_PATH_LIMIT
        && !has_migration_between(backend, target_seq, head_seq)?
    {
        let mut snap = read_live_slim_state(backend)?;
        replay_backward_range(
            backend,
            &mut snap,
            target_seq,
            head_seq,
            current_schema,
            migrations,
        )?;
        return Ok(snap);
    }
    if let Some((snap_seq, mut snap)) =
        read_snapshot_at_or_before(backend, target_seq, current_schema, migrations)?
    {
        replay_forward_range(
            backend,
            &mut snap,
            snap_seq,
            target_seq,
            current_schema,
            migrations,
        )?;
        return Ok(snap);
    }
    if let Some(row) =
        backend.query_one("SELECT seq FROM snapshots ORDER BY seq ASC LIMIT 1", &[])?
    {
        let oldest_seq = Cells(&row).int(0);
        if oldest_seq > target_seq
            && (oldest_seq - target_seq) < target_seq
            && !has_migration_between(backend, target_seq, oldest_seq)?
        {
            let mut snap = read_snapshot(backend, oldest_seq, current_schema, migrations)?
                .ok_or_else(|| StoreError::Corrupt(format!("missing snapshot {oldest_seq}")))?;
            replay_backward_range(
                backend,
                &mut snap,
                target_seq,
                oldest_seq,
                current_schema,
                migrations,
            )?;
            return Ok(snap);
        }
    }
    let mut snap = BoardSnapshot::empty(current_schema);
    replay_forward_range(
        backend,
        &mut snap,
        0,
        target_seq,
        current_schema,
        migrations,
    )?;
    Ok(snap)
}

pub(crate) fn visit_contiguous_events(
    backend: &dyn SqlBackend,
    extra_columns: &str,
    from_exclusive: i64,
    to_inclusive: i64,
    mut visit: impl FnMut(i64, Cells<'_>) -> Result<(), StoreError>,
) -> Result<(), StoreError> {
    const PAGE: i64 = 500;
    let mut cursor = from_exclusive;
    let sql = format!(
        "SELECT seq, {extra_columns} FROM events WHERE seq > ? AND seq <= ? ORDER BY seq ASC LIMIT ?"
    );
    while cursor < to_inclusive {
        let rows = backend.query(&sql, &[cursor.into(), to_inclusive.into(), PAGE.into()])?;
        if rows.is_empty() {
            return Err(StoreError::Corrupt(format!(
                "missing events between seq {cursor} and {to_inclusive}"
            )));
        }
        for row in &rows {
            let cells = Cells(row);
            let seq = cells.int(0);
            if seq != cursor + 1 {
                return Err(StoreError::Corrupt(format!(
                    "gap in events sequence: expected {}, got {seq}",
                    cursor + 1
                )));
            }
            visit(seq, cells)?;
            cursor = seq;
        }
    }
    Ok(())
}

pub(crate) fn replay_forward_range<S: ReplayState>(
    backend: &dyn SqlBackend,
    state: &mut S,
    from_exclusive: i64,
    to_inclusive: i64,
    current_schema: i64,
    migrations: &[Migration],
) -> Result<(), StoreError> {
    visit_contiguous_events(
        backend,
        "schema_version, operation, patch",
        from_exclusive,
        to_inclusive,
        |seq, cells| {
            let event_schema = cells.int(1);
            let operation = cells.text(2);
            let raw_patch = cells.text(3);
            let patch = decode_event_patch(&raw_patch, event_schema, current_schema, migrations)?;
            if operation == "schema.migrated" && patch.is_empty() {
                state.set_seq(seq);
            } else {
                state.apply_forward_patch(&patch)?;
            }
            Ok(())
        },
    )
}

pub(crate) fn replay_backward_range(
    backend: &dyn SqlBackend,
    snap: &mut BoardSnapshot,
    to_inclusive: i64,
    from_inclusive: i64,
    current_schema: i64,
    migrations: &[Migration],
) -> Result<(), StoreError> {
    const PAGE: i64 = 500;
    let mut cursor = from_inclusive;
    while cursor > to_inclusive {
        let rows = backend.query(
            "SELECT seq, schema_version, operation, patch FROM events \
             WHERE seq > ? AND seq <= ? ORDER BY seq DESC LIMIT ?",
            &[to_inclusive.into(), cursor.into(), PAGE.into()],
        )?;
        if rows.is_empty() {
            return Err(StoreError::Corrupt(format!(
                "missing events for backward replay between seq {to_inclusive} and {cursor}"
            )));
        }
        for row in rows {
            let cells = Cells(&row);
            let seq = cells.int(0);
            let event_schema = cells.int(1);
            let operation = cells.text(2);
            if seq != cursor || operation == "schema.migrated" {
                return Err(StoreError::Corrupt(format!(
                    "cannot reverse replay seq {seq} (expected {cursor}, op {operation})"
                )));
            }
            let patch =
                decode_event_patch(&cells.text(3), event_schema, current_schema, migrations)?;
            snap.apply_backward(&patch)?;
            cursor = seq - 1;
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Default)]
pub(crate) struct HistoricalIssueDetails {
    pub(crate) description: Option<String>,
    pub(crate) acceptance: Option<String>,
    pub(crate) evidence: Option<String>,
    pub(crate) notes: Vec<NoteRow>,
    pub(crate) imported_links: Vec<ImportedLinkRow>,
    pub(crate) git_landings: Vec<GitLandingRow>,
}

pub(crate) fn replay_issue_details(
    backend: &dyn SqlBackend,
    issue_id: i64,
    target_seq: i64,
    target_schema: i64,
    migrations: &[Migration],
) -> Result<HistoricalIssueDetails, StoreError> {
    let rows = backend.query(
        "SELECT e.schema_version, e.patch FROM event_subjects s \
         JOIN events e ON e.seq = s.seq \
         WHERE s.issue_id = ? AND s.seq <= ? ORDER BY s.seq ASC",
        &[issue_id.into(), target_seq.into()],
    )?;
    let mut description = None;
    let mut acceptance = None;
    let mut evidence = None;
    let mut notes: BTreeMap<i64, NoteRow> = BTreeMap::new();
    let mut links: BTreeSet<ImportedLinkRow> = BTreeSet::new();
    let mut landings: BTreeSet<GitLandingRow> = BTreeSet::new();

    for row in rows {
        let cells = Cells(&row);
        let event_schema = cells.int(0);
        let patch = decode_event_patch(&cells.text(1), event_schema, target_schema, migrations)?;
        for ip in &patch.issues {
            match ip {
                IssuePatch::Create { issue } if issue.slim.id == issue_id => {
                    description = issue.description.clone();
                    acceptance = issue.acceptance.clone();
                    evidence = issue.evidence.clone();
                }
                IssuePatch::Update { id, fields } if *id == issue_id => {
                    if let Some(d) = &fields.description {
                        description = d.after.clone();
                    }
                    if let Some(a) = &fields.acceptance {
                        acceptance = a.after.clone();
                    }
                    if let Some(e) = &fields.evidence {
                        evidence = e.after.clone();
                    }
                }
                _ => {}
            }
        }
        for delta in &patch.notes {
            if let Some(note) = &delta.after
                && note.issue_id == issue_id
            {
                notes.insert(note.number, note.clone());
            } else if delta.after.is_none()
                && let Some(old) = &delta.before
                && old.issue_id == issue_id
            {
                notes.remove(&old.number);
            }
        }
        for link in &patch.imported_links_removed {
            if link.issue_id == issue_id {
                links.remove(link);
            }
        }
        for link in &patch.imported_links_added {
            if link.issue_id == issue_id {
                links.insert(link.clone());
            }
        }
        for landing in &patch.git_landings_removed {
            if landing.issue_id == issue_id {
                landings.remove(landing);
            }
        }
        for landing in &patch.git_landings_added {
            if landing.issue_id == issue_id {
                landings.insert(landing.clone());
            }
        }
    }

    Ok(HistoricalIssueDetails {
        description,
        acceptance,
        evidence,
        notes: notes.into_values().collect(),
        imported_links: links.into_iter().collect(),
        git_landings: landings.into_iter().collect(),
    })
}

pub(crate) fn replay_issue_descriptions(
    backend: &dyn SqlBackend,
    issue_ids: &[i64],
    target_seq: i64,
    target_schema: i64,
    migrations: &[Migration],
) -> Result<BTreeMap<i64, Option<String>>, StoreError> {
    let mut descriptions: BTreeMap<i64, Option<String>> = BTreeMap::new();
    let chunk_limit = super::backend::MAX_SQL_PARAMS.saturating_sub(1).max(1);
    for chunk in issue_ids.chunks(chunk_limit) {
        let placeholders = vec!["?"; chunk.len()].join(", ");
        let sql = format!(
            "SELECT DISTINCT e.seq, e.schema_version, e.patch \
             FROM event_subjects s JOIN events e ON e.seq = s.seq \
             WHERE s.seq <= ? AND s.issue_id IN ({placeholders}) \
             ORDER BY e.seq ASC"
        );
        let mut params = Vec::with_capacity(1 + chunk.len());
        params.push(target_seq.into());
        for &id in chunk {
            params.push(id.into());
        }
        let wanted: BTreeSet<i64> = chunk.iter().copied().collect();
        for row in backend.query(&sql, &params)? {
            let cells = Cells(&row);
            let patch =
                decode_event_patch(&cells.text(2), cells.int(1), target_schema, migrations)?;
            for ip in &patch.issues {
                match ip {
                    IssuePatch::Create { issue } if wanted.contains(&issue.slim.id) => {
                        descriptions.insert(issue.slim.id, issue.description.clone());
                    }
                    IssuePatch::Update { id, fields } if wanted.contains(id) => {
                        if let Some(d) = &fields.description {
                            descriptions.insert(*id, d.after.clone());
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    Ok(descriptions)
}

pub(crate) fn decode_event_patch(
    raw: &str,
    event_schema: i64,
    target_schema: i64,
    migrations: &[Migration],
) -> Result<Patch, StoreError> {
    if event_schema == target_schema {
        serde_json::from_str(raw)
            .map_err(|error| StoreError::Corrupt(format!("cannot decode event patch: {error}")))
    } else {
        let val: serde_json::Value = serde_json::from_str(raw)
            .map_err(|error| StoreError::Corrupt(format!("cannot parse event patch: {error}")))?;
        migrate::upcast_patch_value(event_schema, target_schema, val, migrations)
    }
}
