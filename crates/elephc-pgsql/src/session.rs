//! Purpose:
//! Tracks persistent PostgreSQL sessions and libpq notice callbacks.
//!
//! Called from:
//! - Connection open, close and the pg_last_notice prelude.
//!
//! Key details:
//! - Persistent owners survive PHP wrapper destruction. A transaction left open
//!   by its last wrapper is rolled back before another request can reuse it.

use super::*;
use std::collections::VecDeque;
use std::ffi::c_void;
use std::rc::{Rc, Weak};

extern "C" {
    fn PQsetNoticeProcessor(
        conn: ffi::Connection,
        callback: unsafe extern "C" fn(*mut c_void, *const c_char),
        arg: *mut c_void,
    ) -> usize;
    fn PQtransactionStatus(conn: ffi::Connection) -> i32;
}

/// Holds notices at a stable address for the lifetime of the libpq connection.
pub(super) type NoticeBuffer = Rc<RefCell<Vec<CString>>>;
pub(super) type Notices = Box<RefCell<Weak<RefCell<Vec<CString>>>>>;

/// A persistent connection attaches notifications to its most recently created PHP wrapper.
pub(super) fn attach(target: &Notices) -> NoticeBuffer {
    let buffer = NoticeBuffer::default();
    *target.borrow_mut() = Rc::downgrade(&buffer);
    buffer
}

thread_local! {
    static LOGGED: RefCell<VecDeque<CString>> = RefCell::default();
    static LOG_TEXT: RefCell<CString> = RefCell::default();
}

/// Queues an extension-generated notice independently of server notice logging.
pub(super) fn client_notice(message: &CStr) {
    LOGGED.with_borrow_mut(|q| q.push_back(message.to_owned()));
}

/// Returns a queued E_NOTICE once the bridge is outside its registry borrow.
#[no_mangle]
pub extern "C" fn elephc_pg_log_next() -> *const c_char {
    LOGGED
        .with_borrow_mut(|q| q.pop_front())
        .map_or(ptr::null(), |text| {
            LOG_TEXT.with_borrow_mut(|slot| {
                *slot = text;
                slot.as_ptr()
            })
        })
}

/// Receives a libpq notice while an owning handle may already be borrowed.
unsafe extern "C" fn notice(arg: *mut c_void, message: *const c_char) {
    if arg.is_null() || message.is_null() || ini::integer(4) != 0 {
        return;
    }
    let active = &*arg.cast::<RefCell<Weak<RefCell<Vec<CString>>>>>();
    let Some(buffer) = active.borrow().upgrade() else {
        return;
    };
    let bytes = CStr::from_ptr(message).to_bytes().trim_ascii_end();
    if let Ok(text) = CString::new(bytes) {
        if ini::integer(5) != 0 {
            LOGGED.with_borrow_mut(|q| q.push_back(text.clone()));
        }
        buffer.borrow_mut().push(text);
    }
}

/// Attaches notice collection before publishing a newly opened connection.
pub(super) unsafe fn notices(conn: ffi::Connection) -> Notices {
    let buffer = Notices::default();
    PQsetNoticeProcessor(conn, notice, std::ptr::from_ref(&*buffer).cast_mut().cast());
    buffer
}

/// Returns the count or clears connection-local notices.
#[no_mangle]
pub extern "C" fn elephc_pg_notices(key: i64, clear: i64) -> i64 {
    HANDLES.with_borrow(|s| {
        s.notices.get(&key).map_or(0, |buffer| {
            let mut notices = buffer.borrow_mut();
            if clear != 0 {
                notices.clear();
            }
            notices.len() as i64
        })
    })
}

/// Returns a buffered notice for immediate copying into a PHP string.
#[no_mangle]
pub extern "C" fn elephc_pg_notice(key: i64, index: i64) -> *const c_char {
    HANDLES.with_borrow(|s| {
        s.notices
            .get(&key)
            .and_then(|buffer| {
                buffer
                    .borrow()
                    .get(usize::try_from(index).ok()?)
                    .map(|n| n.as_ptr())
            })
            .unwrap_or(c"".as_ptr())
    })
}

/// Detaches a PHP wrapper. Persistent transactions live through explicit pg_close.
pub(super) fn close(s: &mut Handles, key: i64) -> i64 {
    s.notices.remove(&key);
    i64::from(s.connections.remove(&key).is_some())
}

/// Drains and rolls back pooled sessions when a worker finishes an HTTP request.
#[no_mangle]
pub extern "C" fn elephc_pg_request_end() {
    HANDLES.with_borrow(|s| {
        for conn in s.pool.values() {
            unsafe {
                advanced::finish_pending(conn.0);
                if PQtransactionStatus(conn.0) != 0 {
                    let r = hooks().timed(|| ffi::PQexec(conn.0, c"ROLLBACK".as_ptr()));
                    if !r.is_null() {
                        ffi::PQclear(r);
                    }
                }
            }
            *conn.1.borrow_mut() = Weak::new();
        }
    });
    HANDLES.with_borrow_mut(|s| {
        s.field_types.clear();
        s.field_tables.clear();
        for notices in s.notices.values() {
            notices.borrow_mut().clear();
        }
    });
    LOGGED.with_borrow_mut(|q| q.clear());
    ini::reset();
}

/// Retries a synchronous command once when libpq has detected a lost session
/// and pgsql.auto_reset_persistent has its retry bit set.
pub(super) unsafe fn run_query(
    conn: ffi::Connection,
    execute: impl Fn() -> ffi::ResultSet,
) -> ffi::ResultSet {
    hooks().timed(|| {
        let result = execute();
        if ini::integer(3) & 2 == 0 || ffi::PQstatus(conn) == 0 {
            return result;
        }
        if !result.is_null() {
            ffi::PQclear(result);
        }
        info::PQreset(conn);
        execute()
    })
}
