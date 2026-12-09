use std::future::Future;
use std::pin::Pin;

use super::error::StoreError;
use super::snapshot::BoardSnapshot;

/// Keep variable `IN (...)` lists below Cloudflare Durable Objects' 100-parameter SQL cap.
pub const MAX_SQL_PARAMS: usize = 90;

#[derive(Debug, Clone, PartialEq)]
pub enum SqlValue {
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

impl From<i64> for SqlValue {
    fn from(value: i64) -> Self {
        SqlValue::Integer(value)
    }
}

impl From<f64> for SqlValue {
    fn from(value: f64) -> Self {
        SqlValue::Real(value)
    }
}

impl From<&str> for SqlValue {
    fn from(value: &str) -> Self {
        SqlValue::Text(value.to_owned())
    }
}

impl From<String> for SqlValue {
    fn from(value: String) -> Self {
        SqlValue::Text(value)
    }
}

impl From<Vec<u8>> for SqlValue {
    fn from(value: Vec<u8>) -> Self {
        SqlValue::Blob(value)
    }
}

impl From<&[u8]> for SqlValue {
    fn from(value: &[u8]) -> Self {
        SqlValue::Blob(value.to_vec())
    }
}

pub(crate) fn text_param(value: Option<&str>) -> SqlValue {
    value.map_or(SqlValue::Null, SqlValue::from)
}

#[derive(Debug, Clone, PartialEq)]
pub struct SqlRow(pub Vec<SqlValue>);

impl SqlRow {
    pub fn get(&self, index: usize) -> Option<&SqlValue> {
        self.0.get(index)
    }
}

pub struct Cells<'r>(pub &'r SqlRow);

impl Cells<'_> {
    pub fn opt_text(&self, index: usize) -> Option<String> {
        match self.0.get(index)? {
            SqlValue::Text(text) => Some(text.clone()),
            SqlValue::Integer(number) => Some(number.to_string()),
            SqlValue::Real(number) => Some(number.to_string()),
            SqlValue::Null | SqlValue::Blob(_) => None,
        }
    }

    pub fn text(&self, index: usize) -> String {
        self.opt_text(index).unwrap_or_default()
    }

    pub fn opt_int(&self, index: usize) -> Option<i64> {
        match self.0.get(index)? {
            SqlValue::Integer(number) => Some(*number),
            _ => None,
        }
    }

    pub fn int(&self, index: usize) -> i64 {
        self.opt_int(index).unwrap_or_default()
    }

    pub fn opt_real(&self, index: usize) -> Option<f64> {
        match self.0.get(index)? {
            SqlValue::Real(number) => Some(*number),
            SqlValue::Integer(number) => Some(*number as f64),
            _ => None,
        }
    }

    pub fn real(&self, index: usize) -> f64 {
        self.opt_real(index).unwrap_or_default()
    }

    pub fn opt_blob(&self, index: usize) -> Option<&[u8]> {
        match self.0.get(index)? {
            SqlValue::Blob(bytes) => Some(bytes.as_slice()),
            _ => None,
        }
    }
}

pub enum TxFailure {
    Store(StoreError),
    Aborted,
}

impl From<StoreError> for TxFailure {
    fn from(error: StoreError) -> Self {
        TxFailure::Store(error)
    }
}

pub trait SqlBackend {
    fn query(&self, sql: &str, params: &[SqlValue]) -> Result<Vec<SqlRow>, StoreError>;
    fn query_one(&self, sql: &str, params: &[SqlValue]) -> Result<Option<SqlRow>, StoreError>;
    fn execute(&self, sql: &str, params: &[SqlValue]) -> Result<usize, StoreError>;
    fn execute_batch(&self, sql: &str) -> Result<(), StoreError>;
    fn last_insert_rowid(&self) -> i64;
    fn run_in_transaction(
        &self,
        work: &mut dyn FnMut(&dyn SqlBackend) -> Result<(), TxFailure>,
    ) -> Result<(), StoreError>;
}

pub(crate) fn read_head_seq(backend: &dyn SqlBackend) -> Result<i64, StoreError> {
    Ok(backend
        .query_one("SELECT coalesce(max(seq), 0) FROM events", &[])?
        .map(|row| Cells(&row).int(0))
        .unwrap_or(0))
}

pub fn in_transaction<T, E>(
    backend: &dyn SqlBackend,
    work: impl FnOnce(&dyn SqlBackend) -> Result<T, E>,
) -> Result<T, E>
where
    E: From<StoreError>,
{
    let mut result: Option<T> = None;
    let mut aborted: Option<E> = None;
    let mut work = Some(work);
    let status = backend.run_in_transaction(&mut |tx_backend| {
        let work = work.take().expect("transaction closure runs once");
        match work(tx_backend) {
            Ok(value) => {
                result = Some(value);
                Ok(())
            }
            Err(error) => {
                aborted = Some(error);
                Err(TxFailure::Aborted)
            }
        }
    });
    match aborted {
        Some(error) => Err(error),
        None => {
            status.map_err(E::from)?;
            Ok(result.expect("transaction produced result on commit"))
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredEvent {
    pub seq: i64,
    pub commit_id: String,
    pub schema_version: i64,
    pub at: String,
    pub author: String,
    pub operation: String,
    pub reason: Option<String>,
    pub branch: Option<String>,
    pub worktree: Option<String>,
    pub patch: String,
}

pub trait HistoryStore: Send + Sync {
    fn snapshot_at_or_before(
        &self,
        seq: i64,
    ) -> Pin<Box<dyn Future<Output = Result<Option<BoardSnapshot>, StoreError>> + Send + '_>>;

    fn events_in_range(
        &self,
        from_exclusive: i64,
        to_inclusive: i64,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<StoredEvent>, StoreError>> + Send + '_>>;
}
