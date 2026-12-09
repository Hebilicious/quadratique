use super::backend::{Cells, SqlBackend, read_head_seq};
use super::bundle::Patch;
use super::commit_id;
use super::engine::SCHEMA;
use super::error::StoreError;
use super::snapshot::{BoardSnapshot, write_snapshot};

#[derive(Clone, Copy)]
pub(crate) struct Migration {
    pub(crate) version: i64,
    pub(crate) name: &'static str,
    pub(crate) apply: fn(&dyn SqlBackend) -> Result<(), StoreError>,
    pub(crate) upcast_patch: fn(serde_json::Value) -> Result<serde_json::Value, StoreError>,
    pub(crate) migrate_snapshot: fn(serde_json::Value) -> Result<serde_json::Value, StoreError>,
}

fn apply_v1(backend: &dyn SqlBackend) -> Result<(), StoreError> {
    backend.execute_batch(SCHEMA)
}

fn identity_json(value: serde_json::Value) -> Result<serde_json::Value, StoreError> {
    Ok(value)
}

pub(crate) const MIGRATIONS: &[Migration] = &[Migration {
    version: 1,
    name: "plain SQLite event-log schema",
    apply: apply_v1,
    upcast_patch: identity_json,
    migrate_snapshot: identity_json,
}];

pub(crate) const SCHEMA_VERSION: i64 = MIGRATIONS.len() as i64;

pub(crate) enum Version {
    Current,
    Behind(usize),
    Ahead(i64),
}

pub(crate) fn compare(found: i64, migrations: &[Migration]) -> Version {
    let known = migrations.len() as i64;
    if found == known {
        Version::Current
    } else if found >= 0 && found < known {
        Version::Behind(found as usize)
    } else {
        Version::Ahead(found)
    }
}

pub(crate) fn schema_version(backend: &dyn SqlBackend) -> Result<i64, StoreError> {
    let has_meta = backend
        .query_one(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta'",
            &[],
        )?
        .is_some();
    if !has_meta {
        return Ok(0);
    }
    let Some(row) =
        backend.query_one("SELECT value FROM meta WHERE key = 'schema_version'", &[])?
    else {
        return Ok(0);
    };
    let text = Cells(&row).text(0);
    text.parse::<i64>()
        .map_err(|_| StoreError::Corrupt(format!("invalid schema_version {text:?}")))
}

pub(crate) fn set_schema_version(backend: &dyn SqlBackend, version: i64) -> Result<(), StoreError> {
    backend.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES ('schema_version', ?)",
        &[version.to_string().into()],
    )?;
    Ok(())
}

fn upcast_json<T: serde::de::DeserializeOwned>(
    kind: &str,
    from_version: i64,
    to_version: i64,
    mut value: serde_json::Value,
    migrations: &[Migration],
    step: impl Fn(&Migration, serde_json::Value) -> Result<serde_json::Value, StoreError>,
) -> Result<T, StoreError> {
    if from_version > to_version {
        return Err(StoreError::Corrupt(format!(
            "cannot downcast {kind} from schema {from_version} to {to_version}"
        )));
    }
    for version in from_version..to_version {
        let index = usize::try_from(version)
            .map_err(|_| StoreError::Corrupt(format!("invalid schema version {version}")))?;
        let migration = migrations.get(index).ok_or_else(|| {
            StoreError::Corrupt(format!("missing migration {} for {kind}", version + 1))
        })?;
        value = step(migration, value)?;
    }
    serde_json::from_value(value)
        .map_err(|error| StoreError::Corrupt(format!("cannot decode upcasted {kind}: {error}")))
}

pub(crate) fn upcast_patch_value(
    from_version: i64,
    to_version: i64,
    value: serde_json::Value,
    migrations: &[Migration],
) -> Result<Patch, StoreError> {
    upcast_json(
        "patch",
        from_version,
        to_version,
        value,
        migrations,
        |migration, v| (migration.upcast_patch)(v),
    )
}

pub(crate) fn upcast_snapshot_json(
    from_version: i64,
    to_version: i64,
    value: serde_json::Value,
    migrations: &[Migration],
) -> Result<BoardSnapshot, StoreError> {
    let mut snapshot: BoardSnapshot = upcast_json(
        "snapshot",
        from_version,
        to_version,
        value,
        migrations,
        |migration, v| (migration.migrate_snapshot)(v),
    )?;
    snapshot.schema_version = to_version;
    Ok(snapshot)
}

pub(crate) fn apply_upgrade_step(
    backend: &dyn SqlBackend,
    migration: &Migration,
    at: &str,
    store_actor: &str,
    snapshot_chunk_size: usize,
) -> Result<i64, StoreError> {
    (migration.apply)(backend)?;
    set_schema_version(backend, migration.version)?;
    let next_seq = read_head_seq(backend)? + 1;
    let commit_id = commit_id::generate(next_seq)?;
    let reason = format!("schema version {}: {}", migration.version, migration.name);
    let patch_json = serde_json::to_string(&Patch::default())
        .map_err(|error| StoreError::Corrupt(error.to_string()))?;
    backend.execute(
        "INSERT INTO events (seq, commit_id, schema_version, at, author, operation, reason, patch, changed_delta) \
         VALUES (?, ?, ?, ?, ?, 'schema.migrated', ?, ?, ?)",
        &[
            next_seq.into(),
            commit_id.into(),
            migration.version.into(),
            at.into(),
            store_actor.into(),
            reason.into(),
            patch_json.into(),
            "".into(),
        ],
    )?;
    let snapshot = super::snapshot::read_live_slim_state(backend)?;
    write_snapshot(backend, &snapshot, snapshot_chunk_size)?;
    Ok(next_seq)
}
