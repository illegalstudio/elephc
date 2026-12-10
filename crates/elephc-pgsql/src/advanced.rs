//! Purpose:
//! Provides asynchronous queries, notification delivery and borrowed socket access.
//!
//! Called from:
//! - The procedural PgSql prelude and the bridge's connection destructor.
//!
//! Key details:
//! - Result handles share the synchronous result registry. Socket streams retain a
//!   connection key rather than owning its operating system descriptor.

use super::{ffi, hooks, parameters, QueryResult, HANDLES};
use std::cell::RefCell;
use std::ffi::{c_char, c_int, c_void, CStr, CString};
use std::ptr;
#[path = "advanced_copy.rs"]
mod copy;
#[path = "advanced_lob.rs"]
mod lob;

use ffi::{Connection, ResultSet};

#[repr(C)]
struct Notify {
    channel: *const c_char,
    pid: c_int,
    payload: *const c_char,
    next: *mut Notify,
}

extern "C" {
    fn PQsendQuery(conn: Connection, query: *const c_char) -> c_int;
    fn PQsendQueryParams(
        conn: Connection,
        query: *const c_char,
        count: c_int,
        types: *const u32,
        values: *const *const c_char,
        lengths: *const c_int,
        formats: *const c_int,
        format: c_int,
    ) -> c_int;
    fn PQsendPrepare(
        conn: Connection,
        name: *const c_char,
        query: *const c_char,
        count: c_int,
        types: *const u32,
    ) -> c_int;
    fn PQsendQueryPrepared(
        conn: Connection,
        name: *const c_char,
        count: c_int,
        values: *const *const c_char,
        lengths: *const c_int,
        formats: *const c_int,
        format: c_int,
    ) -> c_int;
    fn PQgetResult(conn: Connection) -> ResultSet;
    fn PQsetChunkedRowsMode(conn: Connection, size: c_int) -> c_int;
    fn PQconsumeInput(conn: Connection) -> c_int;
    fn PQisBusy(conn: Connection) -> c_int;
    fn PQisnonblocking(conn: Connection) -> c_int;
    fn PQsetnonblocking(conn: Connection, value: c_int) -> c_int;
    fn PQflush(conn: Connection) -> c_int;
    fn PQgetCancel(conn: Connection) -> *mut c_void;
    fn PQcancel(cancel: *mut c_void, error: *mut c_char, size: c_int) -> c_int;
    fn PQfreeCancel(cancel: *mut c_void);
    fn PQnotifies(conn: Connection) -> *mut Notify;
    fn PQfreemem(mem: *mut c_void);
    fn PQbackendPID(conn: Connection) -> c_int;
    fn PQsocket(conn: Connection) -> c_int;
    fn PQsocketPoll(fd: c_int, read: c_int, write: c_int, deadline: i64) -> c_int;
    fn PQtrace(conn: Connection, stream: *mut c_void);
    fn PQuntrace(conn: Connection);
    fn PQsetTraceFlags(conn: Connection, flags: c_int);
    fn getsockname(fd: c_int, address: *mut c_void, length: *mut u32) -> c_int;
    fn dup(fd: c_int) -> c_int;
    fn fdopen(fd: c_int, mode: *const c_char) -> *mut c_void;
    fn fclose(stream: *mut c_void) -> c_int;
    fn close(fd: c_int) -> c_int;
}

thread_local! {
    static TRACE_FILES: RefCell<std::collections::HashMap<Connection, *mut c_void>> = RefCell::default();
    static NOTIFICATION: RefCell<(CString, CString)> = RefCell::default();
    static BYTES: RefCell<CString> = RefCell::default();
}

/// Looks up a live connection and measures only the actual libpq call.
fn on_connection<T>(key: i64, missing: T, body: impl FnOnce(Connection) -> T) -> T {
    HANDLES.with_borrow(|s| {
        s.connections
            .get(&key)
            .map_or(missing, |conn| hooks().timed(|| body(conn.0)))
    })
}

/// Retains a copied or encoded C string until the caller has copied it into PHP.
fn retain(bytes: CString) -> *const c_char {
    BYTES.with_borrow_mut(|slot| {
        *slot = bytes;
        slot.as_ptr()
    })
}

/// Encodes arbitrary binary data for transport across the NUL-terminated extern ABI.
fn hex(bytes: &[u8]) -> CString {
    const DIGITS: &[u8] = b"0123456789abcdef";
    let mut result = Vec::with_capacity(bytes.len() * 2);
    for b in bytes {
        result.extend_from_slice(&[DIGITS[(b >> 4) as usize], DIGITS[(b & 15) as usize]]);
    }
    CString::new(result).expect("hex characters are nonzero")
}

/// Decodes a binary PHP argument whose extern transport uses bin2hex.
unsafe fn unhex(value: *const c_char) -> Option<Vec<u8>> {
    if value.is_null() {
        return None;
    }
    let bytes = CStr::from_ptr(value).to_bytes();
    if bytes.len() % 2 != 0 {
        return None;
    }
    bytes
        .chunks_exact(2)
        .map(|p| {
            let a = char::from(p[0]).to_digit(16)?;
            let b = char::from(p[1]).to_digit(16)?;
            Some((a * 16 + b) as u8)
        })
        .collect()
}

/// Drains an outstanding libpq operation and checks for server command failures.
unsafe fn drain(conn: Connection) -> bool {
    let mut success = true;
    loop {
        let result = PQgetResult(conn);
        if result.is_null() {
            return success;
        }
        let status = ffi::PQresultStatus(result);
        success &= !matches!(status, 5..=7);
        match status {
            4 | 8 => {
                copy::PQputCopyEnd(conn, c"COPY aborted during connection cleanup".as_ptr());
            }
            3 => loop {
                let mut row = ptr::null_mut();
                if copy::PQgetCopyData(conn, &mut row, 0) <= 0 {
                    break;
                }
                PQfreemem(row.cast());
            },
            _ => {}
        }
        ffi::PQclear(result);
    }
}

/// Returns a pooled connection to blocking mode and completes pending wire operations.
pub(super) unsafe fn finish_pending(conn: Connection) {
    PQsetnonblocking(conn, 0);
    drain(conn);
}

/// Sends one asynchronous command. Returns PQflush's three-state result.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_send(
    key: i64,
    op: i64,
    name: *const c_char,
    sql: *const c_char,
    frame: *const c_char,
) -> i64 {
    if sql.is_null() || name.is_null() || frame.is_null() {
        return -1;
    }
    let Some(values) = parameters(CStr::from_ptr(frame).to_bytes()) else {
        return -1;
    };
    let pointers: Vec<_> = values
        .iter()
        .map(|v| v.as_ref().map_or(ptr::null(), |s| s.as_ptr()))
        .collect();
    let Ok(count) = pointers.len().try_into() else {
        return -1;
    };
    on_connection(key, -1, |conn| {
        hooks().note_operation();
        let stale = PQgetResult(conn);
        if !stale.is_null() {
            ffi::PQclear(stale);
            super::session::client_notice(c"There are results on this connection. Call pg_get_result() until it returns FALSE");
        }
        let send = || match op {
            0 => PQsendQuery(conn, sql),
            1 => PQsendQueryParams(
                conn,
                sql,
                count,
                ptr::null(),
                pointers.as_ptr(),
                ptr::null(),
                ptr::null(),
                0,
            ),
            2 => PQsendPrepare(conn, name, sql, 0, ptr::null()),
            3 => PQsendQueryPrepared(
                conn,
                name,
                count,
                pointers.as_ptr(),
                ptr::null(),
                ptr::null(),
                0,
            ),
            _ => 0,
        };
        if send() == 0 {
            if PQisnonblocking(conn) != 0 {
                return -1;
            }
            if super::ini::integer(3) & 2 != 0 && ffi::PQstatus(conn) != 0 {
                super::info::PQreset(conn);
            }
            if send() == 0 {
                return -1;
            }
        }
        PQflush(conn).into()
    })
}

/// Fetches the next result, including server errors needed by pg_result_error_field.
#[no_mangle]
pub extern "C" fn elephc_pg_next_result(key: i64) -> i64 {
    HANDLES.with_borrow_mut(|s| {
        let Some(conn) = s.connections.get(&key) else {
            return 0;
        };
        let raw = hooks().timed(|| unsafe { PQgetResult(conn.0) });
        if raw.is_null() {
            return 0;
        }
        let id = s.key();
        s.results.insert(id, QueryResult(raw));
        s.result_connections.insert(id, key);
        id
    })
}

/// Executes a single connection state transition.
#[no_mangle]
pub extern "C" fn elephc_pg_async_state(key: i64, operation: i64, value: i64) -> i64 {
    on_connection(key, -1, |conn| unsafe {
        match operation {
            0 => PQconsumeInput(conn).into(),
            1 => {
                if PQsetnonblocking(conn, 1) != 0 {
                    return 0;
                }
                PQconsumeInput(conn);
                let busy = PQisBusy(conn);
                PQsetnonblocking(conn, 0);
                busy.into()
            }
            2 => {
                let was = PQisnonblocking(conn);
                if was == 0 && PQsetnonblocking(conn, 1) != 0 {
                    return -1;
                }
                let ret = PQflush(conn);
                if was == 0 {
                    PQsetnonblocking(conn, 0);
                }
                ret.into()
            }
            3 => {
                if PQsetnonblocking(conn, 1) != 0 {
                    return 0;
                }
                let cancel = PQgetCancel(conn);
                if cancel.is_null() {
                    PQsetnonblocking(conn, 0);
                    return 0;
                }
                let mut error = [0; 256];
                let success = PQcancel(cancel, error.as_mut_ptr(), 256);
                PQfreeCancel(cancel);
                drain(conn);
                PQsetnonblocking(conn, 0);
                success.into()
            }
            4 => PQbackendPID(conn).into(),
            5 => PQsetChunkedRowsMode(conn, value as c_int).into(),
            6 => PQsocket(conn).into(),
            // php_pgsql_fd_set_option passes the stream blocking flag directly to libpq.
            7 => i64::from(PQsetnonblocking(conn, (value != 0).into()) == 0),
            _ => -1,
        }
    })
}

/// Polls an OS descriptor with the libpq absolute microsecond deadline.
#[no_mangle]
pub extern "C" fn elephc_pg_poll(fd: i64, read: i64, write: i64, until: i64) -> i64 {
    if fd < 0 || fd > i32::MAX as i64 {
        return -1;
    }
    hooks().timed(|| unsafe {
        PQsocketPoll(fd as i32, (read != 0).into(), (write != 0).into(), until).into()
    })
}

/// Copies a pending notification and frees libpq's notification object.
#[no_mangle]
pub extern "C" fn elephc_pg_notify(key: i64) -> i64 {
    on_connection(key, -1, |conn| unsafe {
        PQconsumeInput(conn);
        let item = PQnotifies(conn);
        if item.is_null() {
            return -1;
        }
        let pid = (*item).pid;
        NOTIFICATION.with_borrow_mut(|n| {
            *n = (
                CStr::from_ptr((*item).channel).into(),
                CStr::from_ptr((*item).payload).into(),
            );
        });
        PQfreemem(item.cast());
        pid.into()
    })
}

/// Returns the previously copied channel or payload for the current PHP call.
#[no_mangle]
pub extern "C" fn elephc_pg_notify_text(payload: i64) -> *const c_char {
    NOTIFICATION.with_borrow(|n| {
        if payload == 0 {
            n.0.as_ptr()
        } else {
            n.1.as_ptr()
        }
    })
}

/// Detaches the trace stream while the owning PGconn is still valid.
pub(super) fn release_connection(conn: Connection) {
    let _ = TRACE_FILES.try_with(|files| {
        if let Some(file) = files.borrow_mut().remove(&conn) {
            unsafe {
                PQuntrace(conn);
                fclose(file);
            }
        }
    });
}

/// Attaches a duplicate of a PHP-opened file descriptor, or releases a previous trace.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_trace(
    key: i64,
    fd: i64,
    flags: i64,
    mode: *const c_char,
) -> i64 {
    on_connection(key, 0, |conn| {
        release_connection(conn);
        if fd == -1 {
            return 1;
        }
        if mode.is_null() {
            return 0;
        }
        let duplicate = dup(fd as c_int);
        if duplicate == -1 {
            return 0;
        }
        let file = fdopen(duplicate, mode);
        if file.is_null() {
            close(duplicate);
            return 0;
        }
        PQtrace(conn, file);
        if flags > 0 {
            PQsetTraceFlags(conn, flags as c_int);
        }
        TRACE_FILES.with_borrow_mut(|files| files.insert(conn, file));
        1
    })
}

/// Extracts the borrowed OS descriptor from an internal packed stream zval.
/// Synthetic user-wrapper resources are resolved through their URI by PHP.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_descriptor(zval: *const u64, socket_only: i64) -> i64 {
    if zval.is_null() || *zval.add(1) as u8 != 9 {
        return -1;
    }
    let fd = *zval as i64;
    if !(0..0x40000000).contains(&fd) {
        return -1;
    }
    if socket_only != 0 {
        let mut storage = [0u64; 16];
        let mut len = std::mem::size_of_val(&storage) as u32;
        if getsockname(fd as c_int, storage.as_mut_ptr().cast(), &mut len) != 0 {
            return -1;
        }
    }
    fd
}
