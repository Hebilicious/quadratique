//! Definitions for the WASI functions that wasi-libc calls.
//!
//! wasi-libc declares each one as `__imported_wasi_snapshot_preview1_<name>`, an import of the
//! `wasi_snapshot_preview1` module. A Worker has no WASI host, so these Rust definitions take
//! their place at link time and the module imports none of them. Doltlite (SQLITE_OS_OTHER,
//! no remotes) reaches them only through `getenv`, `time`, `stat` and libc's start-up code.

use std::os::raw::c_void;

const ERRNO_SUCCESS: i32 = 0;
const ERRNO_BADF: i32 = 8;
const ERRNO_NOENT: i32 = 44;

/// No environment variables.
#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_environ_sizes_get(count: *mut u32, size: *mut u32) -> i32 {
    *count = 0;
    *size = 0;
    ERRNO_SUCCESS
}

#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_environ_get(_environ: *mut c_void, _buf: *mut c_void) -> i32 {
    ERRNO_SUCCESS
}

/// The Worker's clock, in nanoseconds since the Unix epoch.
#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_clock_time_get(_id: i32, _precision: i64, time: *mut u64) -> i32 {
    *time = (js_sys::Date::now() * 1_000_000.0) as u64;
    ERRNO_SUCCESS
}

/// No preopened directories and no file descriptors.
#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_fd_prestat_get(_fd: i32, _out: *mut c_void) -> i32 {
    ERRNO_BADF
}

#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_fd_prestat_dir_name(_fd: i32, _path: *mut u8, _len: i32) -> i32 {
    ERRNO_BADF
}

#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_fd_close(_fd: i32) -> i32 {
    ERRNO_BADF
}

#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_fd_seek(_fd: i32, _offset: i64, _whence: i32, _out: *mut u64) -> i32 {
    ERRNO_BADF
}

#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_path_filestat_get(
    _fd: i32,
    _flags: i32,
    _path: *const u8,
    _len: i32,
    _out: *mut c_void,
) -> i32 {
    ERRNO_NOENT
}

#[repr(C)]
pub struct Ciovec {
    buf: *const u8,
    len: usize,
}

/// stdout and stderr go to the Worker's console.
#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_fd_write(
    fd: i32,
    iovs: *const Ciovec,
    count: usize,
    written: *mut usize,
) -> i32 {
    if fd != 1 && fd != 2 {
        return ERRNO_BADF;
    }
    let mut text = Vec::new();
    for iov in std::slice::from_raw_parts(iovs, count) {
        text.extend_from_slice(std::slice::from_raw_parts(iov.buf, iov.len));
    }
    *written = text.len();
    worker::console_log!("[libc fd {fd}] {}", String::from_utf8_lossy(&text));
    ERRNO_SUCCESS
}

#[no_mangle]
pub unsafe extern "C" fn __imported_wasi_snapshot_preview1_proc_exit(code: i32) -> ! {
    panic!("libc called exit({code})");
}
