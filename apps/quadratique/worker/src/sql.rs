use quadratique_core::store::StoreError;

pub const MAX_SAFE_JS_INT: i64 = (1_i64 << 53) - 1;

pub fn check_safe_js_int(n: i64) -> Result<i64, StoreError> {
    if (-MAX_SAFE_JS_INT..=MAX_SAFE_JS_INT).contains(&n) {
        Ok(n)
    } else {
        Err(StoreError::Engine(format!(
            "integer {n} exceeds Durable Object SQLite safe 53-bit integer range"
        )))
    }
}

pub fn split_sql_statements(sql: &str) -> Vec<String> {
    let mut statements = Vec::new();
    let mut current = String::new();
    let bytes = sql.as_bytes();
    let mut i = 0;
    let mut quote: Option<u8> = None;

    while i < bytes.len() {
        if let Some(q) = quote {
            let ch = sql[i..].chars().next().expect("valid utf8");
            current.push(ch);
            i += ch.len_utf8();
            if bytes[i - ch.len_utf8()] == q {
                if bytes.get(i) == Some(&q) {
                    current.push(ch);
                    i += 1;
                } else {
                    quote = None;
                }
            }
            continue;
        }

        if bytes[i] == b'-' && bytes.get(i + 1) == Some(&b'-') {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
            }
            if i < bytes.len() && bytes[i] == b'\n' {
                current.push('\n');
                i += 1;
            }
            continue;
        }

        if bytes[i] == b'/' && bytes.get(i + 1) == Some(&b'*') {
            i += 2;
            while i < bytes.len() && !(bytes[i] == b'*' && bytes.get(i + 1) == Some(&b'/')) {
                i += 1;
            }
            if i + 1 < bytes.len() {
                i += 2;
            }
            if !current.is_empty() && !current.ends_with(char::is_whitespace) {
                current.push(' ');
            }
            continue;
        }

        let ch = sql[i..].chars().next().expect("valid utf8");
        i += ch.len_utf8();
        if ch == ';' {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                statements.push(trimmed.to_owned());
            }
            current.clear();
        } else {
            if ch == '\'' || ch == '"' {
                quote = Some(ch as u8);
            }
            current.push(ch);
        }
    }

    let trimmed = current.trim();
    if !trimmed.is_empty() {
        statements.push(trimmed.to_owned());
    }
    statements
}

#[cfg(target_arch = "wasm32")]
mod do_backend {
    use quadratique_core::store::{Cells, SqlBackend, SqlRow, SqlValue, StoreError, TxFailure};
    use quadratique_worker_tx_shim::TxShimError;
    use worker::send::SendWrapper;
    use worker::{SqlCursor, SqlStorage, SqlStorageValue, Storage};

    use super::split_sql_statements;

    pub struct DoSqlBackend {
        storage: SendWrapper<Storage>,
        sql: SqlStorage,
    }

    impl DoSqlBackend {
        pub fn new(storage: Storage) -> Self {
            let sql = storage.sql();
            Self {
                storage: SendWrapper::new(storage),
                sql,
            }
        }

        fn exec_cursor(&self, sql: &str, params: &[SqlValue]) -> Result<SqlCursor, StoreError> {
            let bindings = if params.is_empty() {
                None
            } else {
                Some(
                    params
                        .iter()
                        .map(param_to_do)
                        .collect::<Result<Vec<_>, _>>()?,
                )
            };
            self.sql
                .exec(sql, bindings)
                .map_err(|err| StoreError::Engine(err.to_string()))
        }
    }

    fn param_to_do(value: &SqlValue) -> Result<SqlStorageValue, StoreError> {
        Ok(match value {
            SqlValue::Null => SqlStorageValue::Null,
            SqlValue::Integer(n) => SqlStorageValue::Integer(super::check_safe_js_int(*n)?),
            SqlValue::Real(r) => SqlStorageValue::Float(*r),
            SqlValue::Text(s) => SqlStorageValue::String(s.clone()),
            SqlValue::Blob(b) => SqlStorageValue::Blob(b.clone()),
        })
    }

    fn do_to_value(value: SqlStorageValue) -> SqlValue {
        match value {
            SqlStorageValue::Null => SqlValue::Null,
            SqlStorageValue::Boolean(b) => SqlValue::Integer(i64::from(b)),
            SqlStorageValue::Integer(n) => SqlValue::Integer(n),
            SqlStorageValue::Float(r) => SqlValue::Real(r),
            SqlStorageValue::String(s) => SqlValue::Text(s),
            SqlStorageValue::Blob(b) => SqlValue::Blob(b),
        }
    }

    fn drain_cursor(cursor: &SqlCursor) -> Result<Vec<SqlRow>, StoreError> {
        let mut rows = Vec::new();
        for entry in cursor.raw() {
            let values = entry.map_err(|err| StoreError::Engine(err.to_string()))?;
            rows.push(SqlRow(values.into_iter().map(do_to_value).collect()));
        }
        Ok(rows)
    }

    impl SqlBackend for DoSqlBackend {
        fn query(&self, sql: &str, params: &[SqlValue]) -> Result<Vec<SqlRow>, StoreError> {
            let cursor = self.exec_cursor(sql, params)?;
            drain_cursor(&cursor)
        }

        fn query_one(&self, sql: &str, params: &[SqlValue]) -> Result<Option<SqlRow>, StoreError> {
            let cursor = self.exec_cursor(sql, params)?;
            Ok(drain_cursor(&cursor)?.into_iter().next())
        }

        fn execute(&self, sql: &str, params: &[SqlValue]) -> Result<usize, StoreError> {
            let cursor = self.exec_cursor(sql, params)?;
            let _ = drain_cursor(&cursor)?;
            if cursor.rows_written() > 0 {
                let changed = self
                    .query_one("SELECT changes()", &[])?
                    .map(|row| Cells(&row).int(0).max(0) as usize)
                    .unwrap_or(0);
                Ok(changed)
            } else {
                Ok(0)
            }
        }

        fn execute_batch(&self, sql: &str) -> Result<(), StoreError> {
            for stmt in split_sql_statements(sql) {
                let cursor = self.exec_cursor(&stmt, &[])?;
                let _ = drain_cursor(&cursor)?;
            }
            Ok(())
        }

        fn last_insert_rowid(&self) -> i64 {
            self.query_one("SELECT last_insert_rowid()", &[])
                .ok()
                .flatten()
                .map(|row| Cells(&row).int(0))
                .unwrap_or(0)
        }

        fn run_in_transaction(
            &self,
            work: &mut dyn FnMut(&dyn SqlBackend) -> Result<(), TxFailure>,
        ) -> Result<(), StoreError> {
            match quadratique_worker_tx_shim::transaction_sync(self.storage.as_raw(), || work(self))
            {
                Ok(()) | Err(TxShimError::Inner(TxFailure::Aborted)) => Ok(()),
                Err(TxShimError::Inner(TxFailure::Store(error))) => Err(error),
                Err(TxShimError::Nested) => Err(StoreError::Corrupt(
                    "nested storage.transactionSync call is not supported".into(),
                )),
                Err(TxShimError::Runtime(msg)) => Err(StoreError::Engine(msg)),
            }
        }
    }
}

#[cfg(target_arch = "wasm32")]
pub use do_backend::DoSqlBackend;

#[cfg(test)]
mod tests {
    use super::{MAX_SAFE_JS_INT, check_safe_js_int, split_sql_statements};

    #[test]
    fn check_safe_js_int_enforces_53_bit_bounds() {
        assert_eq!(check_safe_js_int(0).unwrap(), 0);
        assert_eq!(check_safe_js_int(MAX_SAFE_JS_INT).unwrap(), MAX_SAFE_JS_INT);
        assert_eq!(
            check_safe_js_int(-MAX_SAFE_JS_INT).unwrap(),
            -MAX_SAFE_JS_INT
        );
        assert!(check_safe_js_int(MAX_SAFE_JS_INT + 1).is_err());
        assert!(check_safe_js_int(-MAX_SAFE_JS_INT - 1).is_err());
        assert!(check_safe_js_int(i64::MAX).is_err());
        assert!(check_safe_js_int(i64::MIN).is_err());
    }

    #[test]
    fn split_sql_statements_handles_quoted_identifiers_and_block_comments() {
        assert_eq!(
            split_sql_statements(r#"CREATE TABLE "a;b" (x TEXT); SELECT 1"#),
            vec![r#"CREATE TABLE "a;b" (x TEXT)"#, "SELECT 1"]
        );
        assert_eq!(
            split_sql_statements(r#"SELECT "a""b;c", 'x''y;z'; SELECT 2"#),
            vec![r#"SELECT "a""b;c", 'x''y;z'"#, "SELECT 2"]
        );
        assert_eq!(
            split_sql_statements("/* ; */ SELECT 1; SELECT/* ; */2"),
            vec!["SELECT 1", "SELECT 2"]
        );
    }
}
