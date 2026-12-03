//! Two SQLite VFSes, written in Rust, for doltlite built with SQLITE_OS_OTHER.
//!
//! - `mem`: every file lives in a `Vec<u8>` of the isolate. Gone when the isolate ends.
//! - `do`: the same in-memory copy, written through to the Durable Object's synchronous SQL
//!   storage (`ctx.storage.sql`) in fixed blocks, and loaded from it when a file is first opened.
//!   A Durable Object is the single owner of its storage and runs one event at a time, so the
//!   VFS needs no locks.
//!
//! The Worker is one thread, so the state is thread-local.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::CStr;
use std::os::raw::{c_char, c_double, c_int, c_void};
use std::rc::Rc;

use worker::{SqlStorage, SqlStorageValue};

use crate::ffi::*;

/// Size of one row of `vfs_blocks` in the Durable Object's storage.
pub const BLOCK: usize = 16 * 1024;

struct FileData {
    key: String,
    bytes: Vec<u8>,
    persistent: bool,
}

type Shared = Rc<RefCell<FileData>>;

#[derive(Default)]
pub struct Stats {
    pub reads: u64,
    pub writes: u64,
    pub bytes_written: u64,
    pub blocks_written: u64,
    pub blocks_loaded: u64,
    /// Rows the Durable Object's SQLite reports written (what the platform bills).
    pub storage_rows_written: u64,
}

thread_local! {
    static FILES: RefCell<HashMap<String, Shared>> = RefCell::new(HashMap::new());
    static STORAGE: RefCell<Option<SqlStorage>> = const { RefCell::new(None) };
    pub static STATS: RefCell<Stats> = RefCell::new(Stats::default());
}

/// Gives the `do` VFS the storage of the Durable Object that runs now.
pub fn set_storage(storage: SqlStorage) {
    storage
        .exec(
            "CREATE TABLE IF NOT EXISTS vfs_files (name TEXT PRIMARY KEY, size INTEGER NOT NULL)",
            None,
        )
        .unwrap();
    storage
        .exec(
            "CREATE TABLE IF NOT EXISTS vfs_blocks (name TEXT NOT NULL, idx INTEGER NOT NULL, data BLOB NOT NULL, PRIMARY KEY (name, idx))",
            None,
        )
        .unwrap();
    STORAGE.with(|s| *s.borrow_mut() = Some(storage));
}

fn count_rows(cursor: worker::SqlCursor) {
    let _ = cursor.raw().count();
    STATS.with(|s| s.borrow_mut().storage_rows_written += cursor.rows_written() as u64);
}

fn with_storage<T>(f: impl FnOnce(&SqlStorage) -> T) -> T {
    STORAGE.with(|s| f(s.borrow().as_ref().expect("the do VFS runs only inside the Durable Object")))
}

/// The bytes each file of the in-memory copy holds.
pub fn file_sizes() -> Vec<(String, usize)> {
    FILES.with(|files| {
        let mut sizes: Vec<_> = files.borrow().values().map(|f| (f.borrow().key.clone(), f.borrow().bytes.len())).collect();
        sizes.sort();
        sizes
    })
}

/// Drops the in-memory copy of the `do` files, so the next open reads them back from storage.
pub fn forget_persistent_files() {
    FILES.with(|files| files.borrow_mut().retain(|_, f| !f.borrow().persistent));
}

// ---- persistence of the `do` VFS ---------------------------------------------------------------

fn load(name: &str) -> Option<Vec<u8>> {
    with_storage(|sql| {
        let size = sql
            .exec("SELECT size FROM vfs_files WHERE name = ?", vec![name.into()])
            .unwrap()
            .raw()
            .next()?
            .unwrap();
        let SqlStorageValue::Integer(size) = size[0] else { panic!("size is not an integer") };
        let mut bytes = vec![0u8; size as usize];
        for row in sql
            .exec("SELECT idx, data FROM vfs_blocks WHERE name = ?", vec![name.into()])
            .unwrap()
            .raw()
        {
            let row = row.unwrap();
            let (SqlStorageValue::Integer(idx), SqlStorageValue::Blob(data)) = (&row[0], &row[1]) else {
                panic!("bad block row")
            };
            let start = *idx as usize * BLOCK;
            let end = (start + data.len()).min(bytes.len());
            if start < end {
                bytes[start..end].copy_from_slice(&data[..end - start]);
            }
            STATS.with(|s| s.borrow_mut().blocks_loaded += 1);
        }
        Some(bytes)
    })
}

fn exists_in_storage(name: &str) -> bool {
    with_storage(|sql| {
        sql.exec("SELECT 1 FROM vfs_files WHERE name = ?", vec![name.into()])
            .unwrap()
            .raw()
            .next()
            .is_some()
    })
}

/// Writes the blocks that cover `[start, end)` and the file's size.
fn store_range(file: &FileData, start: usize, end: usize) {
    with_storage(|sql| {
        sql.exec(
            "INSERT INTO vfs_files (name, size) VALUES (?, ?) ON CONFLICT (name) DO UPDATE SET size = excluded.size",
            vec![file.key.as_str().into(), (file.bytes.len() as i64).into()],
        )
        .map(count_rows)
        .unwrap();
        if start >= end {
            return;
        }
        for idx in start / BLOCK..=(end - 1) / BLOCK {
            let from = idx * BLOCK;
            let to = (from + BLOCK).min(file.bytes.len());
            sql.exec(
                "INSERT OR REPLACE INTO vfs_blocks (name, idx, data) VALUES (?, ?, ?)",
                vec![
                    file.key.as_str().into(),
                    (idx as i64).into(),
                    SqlStorageValue::Blob(file.bytes[from..to].to_vec()),
                ],
            )
            .map(count_rows)
            .unwrap();
            STATS.with(|s| s.borrow_mut().blocks_written += 1);
        }
    })
}

fn store_truncate(file: &FileData) {
    let size = file.bytes.len();
    with_storage(|sql| {
        sql.exec(
            "DELETE FROM vfs_blocks WHERE name = ? AND idx >= ?",
            vec![file.key.as_str().into(), (size.div_ceil(BLOCK) as i64).into()],
        )
        .map(count_rows)
        .unwrap();
    });
    // The last block may now be shorter.
    let last_start = size / BLOCK * BLOCK;
    store_range(file, last_start, size);
}

fn store_delete(name: &str) {
    with_storage(|sql| {
        sql.exec("DELETE FROM vfs_blocks WHERE name = ?", vec![name.into()]).unwrap();
        sql.exec("DELETE FROM vfs_files WHERE name = ?", vec![name.into()]).unwrap();
    })
}

// ---- the VFS ------------------------------------------------------------------------------------

#[repr(C)]
struct File {
    base: sqlite3_file,
    data: *const RefCell<FileData>,
    delete_on_close: bool,
}

unsafe fn file<'a>(f: *mut sqlite3_file) -> &'a RefCell<FileData> {
    &*(*(f as *mut File)).data
}

fn is_persistent(vfs: *mut sqlite3_vfs) -> bool {
    unsafe { !(*vfs).pAppData.is_null() }
}

fn key(vfs: *mut sqlite3_vfs, name: &str) -> String {
    let prefix = if is_persistent(vfs) { "do" } else { "mem" };
    format!("{prefix}:{name}")
}

unsafe extern "C" fn x_open(
    vfs: *mut sqlite3_vfs,
    name: *const c_char,
    out: *mut sqlite3_file,
    flags: c_int,
    out_flags: *mut c_int,
) -> c_int {
    let persistent_vfs = is_persistent(vfs);
    let shared: Shared = if name.is_null() {
        // A temporary file: anonymous, never stored.
        Rc::new(RefCell::new(FileData { key: String::new(), bytes: Vec::new(), persistent: false }))
    } else {
        let name = CStr::from_ptr(name).to_string_lossy().into_owned();
        let key = key(vfs, &name);
        let existing = FILES.with(|files| files.borrow().get(&key).cloned());
        match existing {
            Some(f) => f,
            None => {
                let stored = if persistent_vfs { load(&key) } else { None };
                if stored.is_none() && flags & SQLITE_OPEN_CREATE == 0 {
                    return SQLITE_CANTOPEN;
                }
                let created = stored.is_none();
                let data = FileData { key: key.clone(), bytes: stored.unwrap_or_default(), persistent: persistent_vfs };
                if persistent_vfs && created {
                    store_range(&data, 0, 0);
                }
                let f = Rc::new(RefCell::new(data));
                FILES.with(|files| files.borrow_mut().insert(key, f.clone()));
                f
            }
        }
    };
    let handle = out as *mut File;
    std::ptr::write(
        handle,
        File {
            base: sqlite3_file { methods: &IO_METHODS },
            data: Rc::into_raw(shared),
            delete_on_close: flags & SQLITE_OPEN_DELETEONCLOSE != 0,
        },
    );
    if !out_flags.is_null() {
        *out_flags = flags;
    }
    SQLITE_OK
}

unsafe extern "C" fn x_delete(vfs: *mut sqlite3_vfs, name: *const c_char, _sync: c_int) -> c_int {
    let key = key(vfs, &CStr::from_ptr(name).to_string_lossy());
    FILES.with(|files| files.borrow_mut().remove(&key));
    if is_persistent(vfs) {
        store_delete(&key);
    }
    SQLITE_OK
}

unsafe extern "C" fn x_access(vfs: *mut sqlite3_vfs, name: *const c_char, _flags: c_int, out: *mut c_int) -> c_int {
    let key = key(vfs, &CStr::from_ptr(name).to_string_lossy());
    let cached = FILES.with(|files| files.borrow().contains_key(&key));
    *out = (cached || (is_persistent(vfs) && exists_in_storage(&key))) as c_int;
    SQLITE_OK
}

unsafe extern "C" fn x_full_pathname(_vfs: *mut sqlite3_vfs, name: *const c_char, n_out: c_int, out: *mut c_char) -> c_int {
    let bytes = CStr::from_ptr(name).to_bytes_with_nul();
    if bytes.len() > n_out as usize {
        return SQLITE_CANTOPEN;
    }
    std::ptr::copy_nonoverlapping(bytes.as_ptr() as *const c_char, out, bytes.len());
    SQLITE_OK
}

unsafe extern "C" fn x_randomness(_vfs: *mut sqlite3_vfs, n: c_int, out: *mut c_char) -> c_int {
    for i in 0..n as usize {
        *out.add(i) = (js_sys::Math::random() * 256.0) as u8 as c_char;
    }
    n
}

unsafe extern "C" fn x_sleep(_vfs: *mut sqlite3_vfs, micros: c_int) -> c_int {
    micros
}

fn unix_ms() -> f64 {
    js_sys::Date::now()
}

unsafe extern "C" fn x_current_time(_vfs: *mut sqlite3_vfs, out: *mut c_double) -> c_int {
    *out = 2440587.5 + unix_ms() / 86_400_000.0;
    SQLITE_OK
}

unsafe extern "C" fn x_current_time_int64(_vfs: *mut sqlite3_vfs, out: *mut sqlite3_int64) -> c_int {
    *out = 210_866_760_000_000 + unix_ms() as i64;
    SQLITE_OK
}

unsafe extern "C" fn x_get_last_error(_vfs: *mut sqlite3_vfs, _n: c_int, _out: *mut c_char) -> c_int {
    0
}

unsafe extern "C" fn x_close(f: *mut sqlite3_file) -> c_int {
    let handle = &mut *(f as *mut File);
    let shared = Rc::from_raw(handle.data);
    if handle.delete_on_close {
        let data = shared.borrow();
        if !data.key.is_empty() {
            FILES.with(|files| files.borrow_mut().remove(&data.key));
            if data.persistent {
                store_delete(&data.key);
            }
        }
    }
    drop(shared);
    SQLITE_OK
}

unsafe extern "C" fn x_read(f: *mut sqlite3_file, buf: *mut c_void, amount: c_int, offset: sqlite3_int64) -> c_int {
    STATS.with(|s| s.borrow_mut().reads += 1);
    let data = file(f).borrow();
    let out = std::slice::from_raw_parts_mut(buf as *mut u8, amount as usize);
    let offset = offset as usize;
    let available = data.bytes.len().saturating_sub(offset).min(out.len());
    if available > 0 {
        out[..available].copy_from_slice(&data.bytes[offset..offset + available]);
    }
    if available < out.len() {
        out[available..].fill(0);
        return SQLITE_IOERR_SHORT_READ;
    }
    SQLITE_OK
}

unsafe extern "C" fn x_write(f: *mut sqlite3_file, buf: *const c_void, amount: c_int, offset: sqlite3_int64) -> c_int {
    STATS.with(|s| {
        let mut s = s.borrow_mut();
        s.writes += 1;
        s.bytes_written += amount as u64;
    });
    let mut data = file(f).borrow_mut();
    let input = std::slice::from_raw_parts(buf as *const u8, amount as usize);
    let start = offset as usize;
    let end = start + input.len();
    if data.bytes.len() < end {
        data.bytes.resize(end, 0);
    }
    data.bytes[start..end].copy_from_slice(input);
    if data.persistent {
        store_range(&data, start, end);
    }
    SQLITE_OK
}

unsafe extern "C" fn x_truncate(f: *mut sqlite3_file, size: sqlite3_int64) -> c_int {
    let mut data = file(f).borrow_mut();
    data.bytes.resize(size as usize, 0);
    if data.persistent {
        store_truncate(&data);
    }
    SQLITE_OK
}

unsafe extern "C" fn x_sync(_f: *mut sqlite3_file, _flags: c_int) -> c_int {
    // Writes already went to storage; the Durable Object commits them at the end of the event.
    SQLITE_OK
}

unsafe extern "C" fn x_file_size(f: *mut sqlite3_file, out: *mut sqlite3_int64) -> c_int {
    *out = file(f).borrow().bytes.len() as sqlite3_int64;
    SQLITE_OK
}

unsafe extern "C" fn x_lock(_f: *mut sqlite3_file, _level: c_int) -> c_int {
    SQLITE_OK
}

unsafe extern "C" fn x_check_reserved_lock(_f: *mut sqlite3_file, out: *mut c_int) -> c_int {
    *out = 0;
    SQLITE_OK
}

unsafe extern "C" fn x_file_control(_f: *mut sqlite3_file, _op: c_int, _arg: *mut c_void) -> c_int {
    SQLITE_NOTFOUND
}

unsafe extern "C" fn x_sector_size(_f: *mut sqlite3_file) -> c_int {
    4096
}

unsafe extern "C" fn x_device_characteristics(_f: *mut sqlite3_file) -> c_int {
    0
}

static IO_METHODS: sqlite3_io_methods = sqlite3_io_methods {
    iVersion: 1,
    xClose: Some(x_close),
    xRead: Some(x_read),
    xWrite: Some(x_write),
    xTruncate: Some(x_truncate),
    xSync: Some(x_sync),
    xFileSize: Some(x_file_size),
    xLock: Some(x_lock),
    xUnlock: Some(x_lock),
    xCheckReservedLock: Some(x_check_reserved_lock),
    xFileControl: Some(x_file_control),
    xSectorSize: Some(x_sector_size),
    xDeviceCharacteristics: Some(x_device_characteristics),
};

fn make_vfs(name: &'static CStr, persistent: bool) -> sqlite3_vfs {
    sqlite3_vfs {
        iVersion: 2,
        szOsFile: std::mem::size_of::<File>() as c_int,
        mxPathname: 512,
        pNext: std::ptr::null_mut(),
        zName: name.as_ptr(),
        pAppData: if persistent { 1 as *mut c_void } else { std::ptr::null_mut() },
        xOpen: Some(x_open),
        xDelete: Some(x_delete),
        xAccess: Some(x_access),
        xFullPathname: Some(x_full_pathname),
        xDlOpen: None,
        xDlError: None,
        xDlSym: None,
        xDlClose: None,
        xRandomness: Some(x_randomness),
        xSleep: Some(x_sleep),
        xCurrentTime: Some(x_current_time),
        xGetLastError: Some(x_get_last_error),
        xCurrentTimeInt64: Some(x_current_time_int64),
    }
}

/// SQLite calls this from `sqlite3_initialize` when it is built with SQLITE_OS_OTHER.
#[no_mangle]
pub unsafe extern "C" fn sqlite3_os_init() -> c_int {
    let mem = Box::leak(Box::new(make_vfs(c"mem", false)));
    let durable = Box::leak(Box::new(make_vfs(c"do", true)));
    sqlite3_vfs_register(mem, 1);
    sqlite3_vfs_register(durable, 0);
    SQLITE_OK
}

#[no_mangle]
pub unsafe extern "C" fn sqlite3_os_end() -> c_int {
    SQLITE_OK
}
