use std::io::Read;
use std::path::{Path, PathBuf};

use rusqlite::types::{ToSql, ToSqlOutput, ValueRef};
use rusqlite::{Connection, ErrorCode, OpenFlags, params_from_iter};

use super::backend::{Cells, SqlBackend, SqlRow, SqlValue, TxFailure};
use super::error::StoreError;

const SQLITE_MAGIC: &[u8; 16] = b"SQLite format 3\0";
const DOLTLITE_MAGIC: &[u8; 4] = b"CTLD";

const WRITER_BUSY_TIMEOUT_MS: u64 = 5_000;
const READER_BUSY_TIMEOUT_MS: u64 = 60_000;
const _: () = assert!(READER_BUSY_TIMEOUT_MS > WRITER_BUSY_TIMEOUT_MS);

pub(crate) fn parent_dir(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

pub(crate) fn database_path(path: &Path) -> Result<PathBuf, StoreError> {
    let file_name = path.file_name().ok_or_else(|| {
        StoreError::Io(std::io::Error::new(
            std::io::ErrorKind::InvalidInput,
            format!("{} names no file", path.display()),
        ))
    })?;
    let directory = parent_dir(path);
    refuse_git_work_tree(directory)?;
    std::fs::create_dir_all(directory)?;
    Ok(canonical_folder(directory)?.join(file_name))
}

pub fn canonical_folder(folder: &Path) -> std::io::Result<PathBuf> {
    dunce::canonicalize(folder)
}

pub fn refuse_git_work_tree(directory: &Path) -> Result<(), StoreError> {
    let existing = directory
        .ancestors()
        .find(|ancestor| ancestor.exists())
        .unwrap_or(Path::new("."))
        .canonicalize()?;
    match existing
        .ancestors()
        .find(|ancestor| holds_git(&ancestor.join(".git")))
    {
        Some(work_tree) => Err(StoreError::InsideGitWorkTree(work_tree.to_path_buf())),
        None => Ok(()),
    }
}

/// A sandbox may mount an empty `.git` folder to keep commands from writing one; git does not take it for a
/// repository, so neither does Quadratique.
fn holds_git(dot_git: &Path) -> bool {
    dot_git.is_file() || dot_git.join("HEAD").symlink_metadata().is_ok()
}

pub(crate) fn check_not_doltlite(path: &Path) -> Result<(), StoreError> {
    if has_doltlite_magic(path)? {
        let target_path = if path.file_name() == Some(std::ffi::OsStr::new("workspace.db")) {
            path.with_file_name("workspace.sqlite")
        } else {
            path.to_path_buf()
        };
        return Err(StoreError::UnmigratedDoltlite {
            old_path: path.to_path_buf(),
            target_path,
        });
    }
    if !path.exists() && path.file_name() == Some(std::ffi::OsStr::new("workspace.sqlite")) {
        let legacy = path.with_file_name("workspace.db");
        if has_doltlite_magic(&legacy)? {
            return Err(StoreError::UnmigratedDoltlite {
                old_path: legacy,
                target_path: path.to_path_buf(),
            });
        }
    }
    Ok(())
}

fn has_doltlite_magic(path: &Path) -> Result<bool, StoreError> {
    if !path.is_file() {
        return Ok(false);
    }
    let mut header = [0u8; 4];
    let mut file = std::fs::File::open(path)?;
    Ok(file.read_exact(&mut header).is_ok() && &header == DOLTLITE_MAGIC)
}

fn verify_existing_sqlite_file(path: &Path) -> Result<(), StoreError> {
    let mut header = [0u8; 16];
    let mut file = std::fs::File::open(path)?;
    if file.read_exact(&mut header).is_err() {
        return Err(StoreError::Damaged {
            path: path.to_path_buf(),
            reason: "file is shorter than a SQLite header".to_owned(),
        });
    }
    if &header != SQLITE_MAGIC {
        return Err(StoreError::Damaged {
            path: path.to_path_buf(),
            reason: "file is not a SQLite database".to_owned(),
        });
    }
    Ok(())
}

pub(crate) struct RusqliteBackend {
    connection: Connection,
}

impl RusqliteBackend {
    pub(crate) fn open_writer(path: &Path) -> Result<Self, StoreError> {
        check_not_doltlite(path)?;
        let existed = path.exists();
        if existed {
            verify_existing_sqlite_file(path)?;
        }
        let connection = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE,
        )
        .map_err(|error| map_open_error(path, error))?;
        connection
            .busy_timeout(std::time::Duration::from_millis(WRITER_BUSY_TIMEOUT_MS))
            .map_err(|error| map_open_error(path, error))?;
        let backend = Self { connection };
        if existed {
            verify_store(path, &backend, true)?;
        }
        Ok(backend)
    }

    pub(crate) fn open_reader(path: &Path) -> Result<Self, StoreError> {
        check_not_doltlite(path)?;
        if !path.exists() {
            return Err(StoreError::Damaged {
                path: path.to_path_buf(),
                reason: "store file does not exist".to_owned(),
            });
        }
        verify_existing_sqlite_file(path)?;
        let connection = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .map_err(|error| map_open_error(path, error))?;
        connection
            .busy_timeout(std::time::Duration::from_millis(READER_BUSY_TIMEOUT_MS))
            .map_err(|error| map_open_error(path, error))?;
        let backend = Self { connection };
        verify_store(path, &backend, false)?;
        Ok(backend)
    }
}

pub(crate) fn quick_check(path: &Path, backend: &dyn SqlBackend) -> Result<(), StoreError> {
    let check = backend
        .query_one("PRAGMA quick_check(1)", &[])
        .map_err(|error| damaged_from_store_error(path, error))?;
    let ok = check.is_some_and(|row| Cells(&row).text(0) == "ok");
    if !ok {
        return Err(StoreError::Damaged {
            path: path.to_path_buf(),
            reason: "PRAGMA quick_check failed".to_owned(),
        });
    }
    Ok(())
}

fn verify_store(
    path: &Path,
    backend: &RusqliteBackend,
    run_quick_check: bool,
) -> Result<(), StoreError> {
    if run_quick_check {
        quick_check(path, backend)?;
    }
    let has_meta = backend
        .query_one(
            "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'meta'",
            &[],
        )
        .map_err(|error| damaged_from_store_error(path, error))?
        .is_some();
    if !has_meta {
        return Err(StoreError::Damaged {
            path: path.to_path_buf(),
            reason: "SQLite database lacks Quadratique metadata".to_owned(),
        });
    }
    Ok(())
}

fn is_sqlite_lock(error: &rusqlite::Error) -> bool {
    matches!(
        error.sqlite_error_code(),
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked)
    )
}

fn engine_error(error: rusqlite::Error) -> StoreError {
    StoreError::Engine(error.to_string())
}

fn map_open_error(path: &Path, error: rusqlite::Error) -> StoreError {
    if is_sqlite_lock(&error) {
        engine_error(error)
    } else {
        StoreError::Damaged {
            path: path.to_path_buf(),
            reason: error.to_string(),
        }
    }
}

fn damaged_from_store_error(path: &Path, error: StoreError) -> StoreError {
    match error {
        StoreError::Engine(reason)
            if !reason.contains("database is locked")
                && !reason.contains("database table is locked") =>
        {
            StoreError::Damaged {
                path: path.to_path_buf(),
                reason,
            }
        }
        other => other,
    }
}

struct SqlParam<'a>(&'a SqlValue);

impl ToSql for SqlParam<'_> {
    fn to_sql(&self) -> rusqlite::Result<ToSqlOutput<'_>> {
        match self.0 {
            SqlValue::Null => Ok(ToSqlOutput::Borrowed(ValueRef::Null)),
            SqlValue::Integer(n) => Ok(ToSqlOutput::Borrowed(ValueRef::Integer(*n))),
            SqlValue::Real(r) => Ok(ToSqlOutput::Borrowed(ValueRef::Real(*r))),
            SqlValue::Text(s) => Ok(ToSqlOutput::Borrowed(ValueRef::Text(s.as_bytes()))),
            SqlValue::Blob(b) => Ok(ToSqlOutput::Borrowed(ValueRef::Blob(b.as_slice()))),
        }
    }
}

fn read_row(row: &rusqlite::Row<'_>, column_count: usize) -> rusqlite::Result<SqlRow> {
    let mut values = Vec::with_capacity(column_count);
    for index in 0..column_count {
        let value = match row.get_ref(index)? {
            ValueRef::Null => SqlValue::Null,
            ValueRef::Integer(n) => SqlValue::Integer(n),
            ValueRef::Real(r) => SqlValue::Real(r),
            ValueRef::Text(bytes) => SqlValue::Text(String::from_utf8_lossy(bytes).into_owned()),
            ValueRef::Blob(bytes) => SqlValue::Blob(bytes.to_vec()),
        };
        values.push(value);
    }
    Ok(SqlRow(values))
}

struct RollbackGuard<'a> {
    connection: &'a Connection,
    disarmed: bool,
}

impl Drop for RollbackGuard<'_> {
    fn drop(&mut self) {
        if !self.disarmed {
            let _ = self.connection.execute_batch("ROLLBACK");
        }
    }
}

impl SqlBackend for RusqliteBackend {
    fn query(&self, sql: &str, params: &[SqlValue]) -> Result<Vec<SqlRow>, StoreError> {
        let mut statement = self.connection.prepare_cached(sql).map_err(engine_error)?;
        let column_count = statement.column_count();
        let rows = statement
            .query_map(params_from_iter(params.iter().map(SqlParam)), |row| {
                read_row(row, column_count)
            })
            .map_err(engine_error)?
            .collect::<rusqlite::Result<Vec<_>>>()
            .map_err(engine_error)?;
        Ok(rows)
    }

    fn query_one(&self, sql: &str, params: &[SqlValue]) -> Result<Option<SqlRow>, StoreError> {
        let mut statement = self.connection.prepare_cached(sql).map_err(engine_error)?;
        let column_count = statement.column_count();
        let mut rows = statement
            .query(params_from_iter(params.iter().map(SqlParam)))
            .map_err(engine_error)?;
        match rows.next().map_err(engine_error)? {
            Some(row) => Ok(Some(read_row(row, column_count).map_err(engine_error)?)),
            None => Ok(None),
        }
    }

    fn execute(&self, sql: &str, params: &[SqlValue]) -> Result<usize, StoreError> {
        let mut statement = self.connection.prepare_cached(sql).map_err(engine_error)?;
        statement
            .execute(params_from_iter(params.iter().map(SqlParam)))
            .map_err(engine_error)
    }

    fn execute_batch(&self, sql: &str) -> Result<(), StoreError> {
        self.connection.execute_batch(sql).map_err(engine_error)
    }

    fn last_insert_rowid(&self) -> i64 {
        self.connection.last_insert_rowid()
    }

    fn run_in_transaction(
        &self,
        work: &mut dyn FnMut(&dyn SqlBackend) -> Result<(), TxFailure>,
    ) -> Result<(), StoreError> {
        self.connection
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(engine_error)?;
        let mut guard = RollbackGuard {
            connection: &self.connection,
            disarmed: false,
        };
        match work(self) {
            Ok(()) => {
                self.connection
                    .execute_batch("COMMIT")
                    .map_err(engine_error)?;
                guard.disarmed = true;
                Ok(())
            }
            Err(TxFailure::Aborted) => Ok(()),
            Err(TxFailure::Store(error)) => Err(error),
        }
    }
}
