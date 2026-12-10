use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex, PoisonError};

use futures::stream::BoxStream;

use super::bundle::Bundle;
use super::error::StoreError;
use super::snapshot::BoardSnapshot;
use super::transfer::{ExportReport, ImportReport, VerifyReport};
use super::tx::Tx;
use super::types::{AsOf, Call, Commit, Written};
use super::view::View;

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

pub fn read_head_seq(backend: &dyn SqlBackend) -> Result<i64, StoreError> {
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

pub enum TxControl {
    Proceed,
    Abort,
}

#[derive(Debug, Clone)]
pub enum CommitEvent {
    Commit(Box<Commit>),
    Lagged(u64),
}

pub type CommitReceiver = BoxStream<'static, CommitEvent>;

pub type WriteWork =
    Box<dyn for<'c> FnOnce(&mut Tx<'c>) -> Result<TxControl, StoreError> + Send + 'static>;

pub type ReadWork = Box<dyn for<'c> FnOnce(&View<'c>) -> Result<(), StoreError> + Send + 'static>;

pub type BackendWork = Box<dyn FnOnce(&dyn SqlBackend) -> Result<(), StoreError> + Send + 'static>;

pub type DriverFuture<'a, T> = Pin<Box<dyn Future<Output = Result<T, StoreError>> + Send + 'a>>;

pub trait StoreDriver: Send + Sync {
    fn write_erased<'a>(&'a self, call: Call, work: WriteWork) -> DriverFuture<'a, Option<Commit>>;

    fn read_erased<'a>(&'a self, as_of: AsOf, work: ReadWork) -> DriverFuture<'a, ()>;

    fn subscribe(&self) -> CommitReceiver;

    fn subscribe_at(&self) -> (i64, CommitReceiver);

    fn history_store(&self) -> Option<Arc<dyn HistoryStore>> {
        None
    }

    fn unversioned_read_erased<'a>(&'a self, work: BackendWork) -> DriverFuture<'a, ()> {
        let _ = work;
        Box::pin(async { Err(StoreError::Closed) })
    }

    fn unversioned_write_erased<'a>(&'a self, work: BackendWork) -> DriverFuture<'a, ()> {
        let _ = work;
        Box::pin(async { Err(StoreError::Closed) })
    }

    fn export_bundle<'a>(&'a self, gzip: bool) -> DriverFuture<'a, (Vec<u8>, ExportReport)> {
        let _ = gzip;
        Box::pin(async { Err(StoreError::Closed) })
    }

    fn import_bundle<'a>(&'a self, bundle: Bundle, force: bool) -> DriverFuture<'a, ImportReport> {
        let _ = (bundle, force);
        Box::pin(async { Err(StoreError::Closed) })
    }

    fn verify_bundle<'a>(&'a self) -> DriverFuture<'a, VerifyReport> {
        Box::pin(async { Err(StoreError::Closed) })
    }
}

#[derive(Clone)]
pub struct Store {
    driver: Arc<dyn StoreDriver>,
}

impl Store {
    pub fn from_driver(driver: Arc<dyn StoreDriver>) -> Self {
        Self { driver }
    }

    pub async fn write<T, E, F>(&self, call: Call, work: F) -> Result<Written<T>, E>
    where
        T: Send + 'static,
        E: From<StoreError> + Send + 'static,
        F: for<'c> FnOnce(&mut Tx<'c>) -> Result<T, E> + Send + 'static,
    {
        let outcome: Arc<Mutex<Option<Result<T, E>>>> = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&outcome);
        let erased = Box::new(move |tx: &mut Tx<'_>| match work(tx) {
            Ok(value) => {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(Ok(value));
                Ok(TxControl::Proceed)
            }
            Err(error) => {
                *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(Err(error));
                Ok(TxControl::Abort)
            }
        });
        let committed = self.driver.write_erased(call, erased).await;
        match outcome
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
        {
            Some(Ok(value)) => Ok(Written {
                value,
                commit: committed.map_err(E::from)?,
            }),
            Some(Err(error)) => Err(error),
            None => Err(E::from(committed.err().unwrap_or(StoreError::Closed))),
        }
    }

    pub async fn read<T, E, F>(&self, as_of: AsOf, work: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<StoreError> + Send + 'static,
        F: for<'c> FnOnce(&View<'c>) -> Result<T, E> + Send + 'static,
    {
        let outcome: Arc<Mutex<Option<Result<T, E>>>> = Arc::new(Mutex::new(None));
        let slot = Arc::clone(&outcome);
        let erased = Box::new(move |view: &View<'_>| {
            *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(work(view));
            Ok(())
        });
        take_outcome(&outcome, self.driver.read_erased(as_of, erased).await)
    }

    pub async fn unversioned_read<T, E, F>(&self, work: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<StoreError> + Send + 'static,
        F: FnOnce(&dyn SqlBackend) -> Result<T, E> + Send + 'static,
    {
        let (outcome, erased) = capture_backend(work);
        take_outcome(&outcome, self.driver.unversioned_read_erased(erased).await)
    }

    pub async fn unversioned_write<T, E, F>(&self, work: F) -> Result<T, E>
    where
        T: Send + 'static,
        E: From<StoreError> + Send + 'static,
        F: FnOnce(&dyn SqlBackend) -> Result<T, E> + Send + 'static,
    {
        let (outcome, erased) = capture_backend(work);
        take_outcome(&outcome, self.driver.unversioned_write_erased(erased).await)
    }

    pub fn subscribe(&self) -> CommitReceiver {
        self.driver.subscribe()
    }

    pub fn subscribe_at(&self) -> (i64, CommitReceiver) {
        self.driver.subscribe_at()
    }

    pub fn history_store(&self) -> Option<Arc<dyn HistoryStore>> {
        self.driver.history_store()
    }

    pub async fn export_bundle(&self, gzip: bool) -> Result<(Vec<u8>, ExportReport), StoreError> {
        self.driver.export_bundle(gzip).await
    }

    pub async fn import_bundle(
        &self,
        bundle: Bundle,
        force: bool,
    ) -> Result<ImportReport, StoreError> {
        self.driver.import_bundle(bundle, force).await
    }

    pub async fn verify_bundle(&self) -> Result<VerifyReport, StoreError> {
        self.driver.verify_bundle().await
    }
}

type OutcomeSlot<T, E> = Arc<Mutex<Option<Result<T, E>>>>;

fn capture_backend<T, E, F>(work: F) -> (OutcomeSlot<T, E>, BackendWork)
where
    T: Send + 'static,
    E: Send + 'static,
    F: FnOnce(&dyn SqlBackend) -> Result<T, E> + Send + 'static,
{
    let outcome = Arc::new(Mutex::new(None));
    let slot = Arc::clone(&outcome);
    let erased = Box::new(move |db: &dyn SqlBackend| {
        *slot.lock().unwrap_or_else(PoisonError::into_inner) = Some(work(db));
        Ok(())
    });
    (outcome, erased)
}

fn take_outcome<T, E: From<StoreError>>(
    outcome: &Mutex<Option<Result<T, E>>>,
    driver_result: Result<(), StoreError>,
) -> Result<T, E> {
    driver_result.map_err(E::from)?;
    match outcome
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
    {
        Some(result) => result,
        None => Err(E::from(StoreError::Closed)),
    }
}
