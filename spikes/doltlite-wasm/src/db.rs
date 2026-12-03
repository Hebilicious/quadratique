//! A small safe wrapper over the doltlite connection: open, run a script, query rows as text.

use std::ffi::{CStr, CString};
use std::ptr;

use crate::ffi::*;

pub struct Db {
    raw: *mut sqlite3,
}

pub type Rows = Vec<Vec<Option<String>>>;

impl Db {
    pub fn open(path: &str, vfs: &str) -> Result<Db, String> {
        let path = CString::new(path).unwrap();
        let vfs = CString::new(vfs).unwrap();
        let mut raw = ptr::null_mut();
        let rc = unsafe {
            sqlite3_open_v2(path.as_ptr(), &mut raw, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, vfs.as_ptr())
        };
        let db = Db { raw };
        if rc != SQLITE_OK {
            return Err(format!("open failed ({rc}): {}", db.error()));
        }
        Ok(db)
    }

    fn error(&self) -> String {
        if self.raw.is_null() {
            return "no connection".into();
        }
        unsafe { CStr::from_ptr(sqlite3_errmsg(self.raw)).to_string_lossy().into_owned() }
    }

    pub fn exec(&self, sql: &str) -> Result<(), String> {
        let sql = CString::new(sql).unwrap();
        let mut message = ptr::null_mut();
        let rc = unsafe { sqlite3_exec(self.raw, sql.as_ptr(), None, ptr::null_mut(), &mut message) };
        if rc != SQLITE_OK {
            let text = if message.is_null() {
                self.error()
            } else {
                let text = unsafe { CStr::from_ptr(message).to_string_lossy().into_owned() };
                unsafe { sqlite3_free(message as *mut _) };
                text
            };
            return Err(format!("exec failed ({rc}): {text}"));
        }
        Ok(())
    }

    pub fn query(&self, sql: &str, params: &[&str]) -> Result<Rows, String> {
        let text = CString::new(sql).unwrap();
        let mut stmt = ptr::null_mut();
        let rc = unsafe { sqlite3_prepare_v2(self.raw, text.as_ptr(), -1, &mut stmt, ptr::null_mut()) };
        if rc != SQLITE_OK {
            return Err(format!("prepare failed ({rc}) for {sql}: {}", self.error()));
        }
        for (i, param) in params.iter().enumerate() {
            unsafe {
                sqlite3_bind_text(stmt, i as i32 + 1, param.as_ptr() as *const _, param.len() as i32, SQLITE_TRANSIENT)
            };
        }
        let mut rows = Vec::new();
        let result = loop {
            match unsafe { sqlite3_step(stmt) } {
                SQLITE_ROW => {
                    let n = unsafe { sqlite3_column_count(stmt) };
                    let row = (0..n)
                        .map(|i| unsafe {
                            if sqlite3_column_type(stmt, i) == SQLITE_NULL {
                                None
                            } else {
                                let p = sqlite3_column_text(stmt, i);
                                let len = sqlite3_column_bytes(stmt, i) as usize;
                                Some(String::from_utf8_lossy(std::slice::from_raw_parts(p, len)).into_owned())
                            }
                        })
                        .collect();
                    rows.push(row);
                }
                SQLITE_DONE => break Ok(rows),
                rc => break Err(format!("step failed ({rc}) for {sql}: {}", self.error())),
            }
        };
        unsafe { sqlite3_finalize(stmt) };
        result
    }

    pub fn one(&self, sql: &str, params: &[&str]) -> Result<Option<String>, String> {
        let rows = self.query(sql, params)?;
        Ok(rows.into_iter().next().and_then(|row| row.into_iter().next().flatten()))
    }
}

impl Drop for Db {
    fn drop(&mut self) {
        unsafe { sqlite3_close_v2(self.raw) };
    }
}
