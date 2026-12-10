use std::fs::File;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use quadratique_core::store::transfer::{
    export_backend, import_into_backend, prepare_import, verify_backend,
};

use super::backend::SqlBackend;
use super::engine::{
    RusqliteBackend, database_path, parent_dir, quick_check, refuse_git_work_tree,
};
use super::error::StoreError;
use super::migrate::{SCHEMA_VERSION, schema_version};

pub use quadratique_core::store::transfer::{ExportReport, ImportReport, VerifyReport};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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

fn with_checked_reader<T>(
    path: &Path,
    run_quick_check: bool,
    work: impl FnOnce(&dyn SqlBackend, i64) -> Result<T, StoreError>,
) -> Result<T, StoreError> {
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
    backend.execute_batch("BEGIN")?;
    let outcome = work(&backend, schema);
    let _ = backend.execute_batch("COMMIT");
    outcome
}

pub fn export_store<W: Write>(path: &Path, writer: W) -> Result<ExportReport, StoreError> {
    with_checked_reader(path, false, |backend, found_schema| {
        export_backend(backend, found_schema, writer)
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

    let bundle = prepare_import(reader)?;

    let seq_id = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = target
        .file_name()
        .and_then(|name| name.to_str())
        .unwrap_or("workspace.sqlite");
    let tmp_path =
        target.with_file_name(format!("{file_name}.tmp.{}.{seq_id}", std::process::id()));
    let mut guard = TempFileGuard::new(tmp_path.clone());

    let report = {
        let backend = RusqliteBackend::open_writer(&tmp_path)?;
        import_into_backend(&backend, &bundle)?
    };

    File::open(&tmp_path)?.sync_all()?;
    remove_sqlite_sidecars(&target);
    std::fs::rename(&tmp_path, &target)?;
    remove_sqlite_sidecars(&target);
    guard.disarm();

    Ok(report)
}

pub fn verify_store(path: &Path) -> Result<VerifyReport, StoreError> {
    with_checked_reader(path, true, verify_backend)
}
