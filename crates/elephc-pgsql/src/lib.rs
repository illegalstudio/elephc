//! Purpose:
//! Owns libpq connections and results for the compiled PostgreSQL extension.
//!
//! Called from:
//! - The compiler's procedural pgsql prelude via the native C ABI.
//!
//! Key details:
//! - PHP objects hold checked integer keys. Only the bridge can dereference
//!   libpq pointers. Buffered PGresults can outlive the originating connection.

mod advanced;
mod ffi;
mod info;
mod ini;
mod relational;
mod session;
use std::rc::Rc;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::{c_char, CStr, CString};
use std::ptr;

use elephc_monitoring_contract::EventHooks;

extern "C" {
    static elephc_monitor_active: u64;
    static elephc_monitor_event_active_fn: usize;
    static elephc_instr_io_fn: usize;
    static elephc_instr_wait_fn: usize;
    static elephc_instr_query_fn: usize;
}

/// Reads database monitoring slots installed in the compiled program.
fn hooks() -> EventHooks {
    unsafe {
        EventHooks::new(
            elephc_monitor_active != 0,
            elephc_monitor_event_active_fn,
            elephc_instr_io_fn,
            elephc_instr_wait_fn,
        )
    }
}

struct Connection(ffi::Connection, session::Notices);
impl Drop for Connection {
    /// Returns a connection to libpq exactly once.
    fn drop(&mut self) {
        advanced::release_connection(self.0);
        unsafe { ffi::PQfinish(self.0) }
    }
}

struct QueryResult(ffi::ResultSet);
impl Drop for QueryResult {
    /// Releases all rows and metadata in a buffered result.
    fn drop(&mut self) {
        unsafe { ffi::PQclear(self.0) }
    }
}

#[derive(Default)]
struct Handles {
    next: i64,
    connections: HashMap<i64, Rc<Connection>>,
    notices: HashMap<i64, session::NoticeBuffer>,
    pool: HashMap<Vec<u8>, Rc<Connection>>,
    results: HashMap<i64, QueryResult>,
    result_connections: HashMap<i64, i64>,
    field_types: HashMap<u32, CString>,
    field_tables: HashMap<u32, CString>,
    error: CString,
}

impl Handles {
    /// Assigns a fresh key, reserving zero for failed operations.
    fn key(&mut self) -> i64 {
        self.next = self
            .next
            .checked_add(1)
            .expect("pgsql handle space exhausted");
        self.next
    }
}

thread_local! { static HANDLES: RefCell<Handles> = RefCell::default(); }

/// Opens a connection from libpq conninfo and preserves errors after failed opens.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_connect(
    info: *const c_char,
    flags: i64,
    persistent: i64,
    max_links: i64,
    max_persistent: i64,
) -> i64 {
    if info.is_null() {
        return 0;
    }
    HANDLES.with_borrow_mut(|store| {
        let mut pool_key = CStr::from_ptr(info).to_bytes_with_nul().to_vec();
        pool_key.extend_from_slice(&(flags & !2).to_ne_bytes());
        let pooled = if persistent != 0 {
            store.pool.get(&pool_key).cloned()
        } else {
            None
        };
        let conn = if let Some(conn) = pooled {
            if flags & 2 != 0 {
                advanced::finish_pending(conn.0);
                hooks().timed(|| info::PQreset(conn.0));
            }
            if ini::integer(3) & 1 != 0 {
                let probe = hooks().timed(|| ffi::PQexec(conn.0, c"SELECT 1".as_ptr()));
                if !probe.is_null() { ffi::PQclear(probe); }
            }
            if ffi::PQstatus(conn.0) == 1 {
                hooks().timed(|| info::PQreset(conn.0));
            }
            if ffi::PQstatus(conn.0) != 0 {
                store.error = c"PostgreSQL connection lost, unable to reconnect".to_owned();
                store.pool.remove(&pool_key);
                return 0;
            }
            let reset = hooks().timed(|| ffi::PQexec(conn.0, c"RESET ALL".as_ptr()));
            if !reset.is_null() {
                ffi::PQclear(reset);
            }
            conn
        } else {
            let active = store
                .connections
                .values()
                .filter(|c| !store.pool.values().any(|p| Rc::ptr_eq(c, p)))
                .count()
                + store.pool.len();
            if max_links != -1 && active as i64 >= max_links {
                store.error = CString::new(format!("Cannot create new link. Too many open links ({active})")).unwrap();
                return 0;
            }
            if persistent != 0 && max_persistent != -1 && store.pool.len() as i64 >= max_persistent
            {
                store.error = CString::new(format!("Cannot create new link. Too many open persistent links ({})", store.pool.len())).unwrap();
                return 0;
            }
            let raw = hooks().timed(|| {
                if persistent == 0 && flags & 4 != 0 {
                    ffi::PQconnectStart(info)
                } else {
                    ffi::PQconnectdb(info)
                }
            });
            if raw.is_null() {
                return 0;
            }
            if ffi::PQstatus(raw) == 1 {
                let text = CStr::from_ptr(ffi::PQerrorMessage(raw)).to_string_lossy();
                store.error = CString::new(format!("Unable to connect to PostgreSQL server: {}", text.trim_end())).unwrap();
                ffi::PQfinish(raw);
                return 0;
            }
            let conn = Rc::new(Connection(raw, session::notices(raw)));
            if persistent != 0 {
                store.pool.insert(pool_key, conn.clone());
            }
            conn
        };
        let key = store.key();
        store.notices.insert(key, session::attach(&conn.1));
        store.connections.insert(key, conn);
        key
    })
}

/// Polls an asynchronous connect. Zero is PGRES_POLLING_FAILED.
#[no_mangle]
pub extern "C" fn elephc_pg_connect_poll(key: i64) -> i64 {
    HANDLES.with_borrow(|s| {
        s.connections
            .get(&key)
            .map_or(0, |conn| unsafe { ffi::PQconnectPoll(conn.0).into() })
    })
}

/// Returns the last libpq error for the connection or a failed connect.
#[no_mangle]
pub extern "C" fn elephc_pg_error(key: i64) -> *const c_char {
    HANDLES.with_borrow(|s| {
        s.connections.get(&key).map_or_else(
            || s.error.as_ptr(),
            |conn| unsafe { ffi::PQerrorMessage(conn.0) },
        )
    })
}

/// Releases a connection independently of outstanding materialized results.
#[no_mangle]
pub extern "C" fn elephc_pg_close(key: i64) -> i64 {
    HANDLES.with_borrow_mut(|s| session::close(s, key))
}

/// Releases a query result, leaving other result handles valid.
#[no_mangle]
pub extern "C" fn elephc_pg_free(key: i64) -> i64 {
    HANDLES.with_borrow_mut(|s| {
        s.result_connections.remove(&key);
        s.results.remove(&key).is_some().into()
    })
}

/// Decodes consecutive decimal-length-prefixed parameter bodies. A negative-one
/// length represents SQL NULL. Text parameters end at their first NUL as in php-src.
fn parameters(mut bytes: &[u8]) -> Option<Vec<Option<CString>>> {
    let mut values = Vec::new();
    while !bytes.is_empty() {
        let sep = bytes.iter().position(|b| *b == b':')?;
        let length = std::str::from_utf8(&bytes[..sep]).ok()?;
        bytes = &bytes[sep + 1..];
        if length == "-1" {
            values.push(None);
        } else {
            let size = length.parse::<usize>().ok()?;
            let (value, rest) = bytes.split_at_checked(size)?;
            let prefix = value.split(|b| *b == 0).next()?;
            values.push(Some(CString::new(prefix).ok()?));
            bytes = rest;
        }
    }
    Some(values)
}

/// Executes a simple or parameterized query with libpq text results.
/// A zero parameterized flag selects the simple query protocol.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_exec(
    key: i64,
    query: *const c_char,
    frame: *const c_char,
    parameterized: i64,
) -> i64 {
    if query.is_null() || (parameterized != 0 && frame.is_null()) {
        return 0;
    }
    HANDLES.with_borrow_mut(|store| {
        let Some(conn) = store.connections.get(&key) else {
            return 0;
        };
        let monitor = hooks();
        monitor.note_operation();
        if monitor.is_active() && elephc_instr_query_fn != 0 {
            let report: unsafe extern "C" fn(*const u8, usize) =
                std::mem::transmute(elephc_instr_query_fn);
            let sql = CStr::from_ptr(query).to_bytes();
            report(sql.as_ptr(), sql.len());
        }
        let raw = if parameterized == 0 {
            session::run_query(conn.0, || ffi::PQexec(conn.0, query))
        } else {
            let Some(values) = parameters(CStr::from_ptr(frame).to_bytes()) else {
                return 0;
            };
            let pointers: Vec<_> = values
                .iter()
                .map(|v| v.as_ref().map_or(ptr::null(), |s| s.as_ptr()))
                .collect();
            let Ok(count) = pointers.len().try_into() else {
                return 0;
            };
            session::run_query(conn.0, || {
                ffi::PQexecParams(
                    conn.0,
                    query,
                    count,
                    ptr::null(),
                    pointers.as_ptr(),
                    ptr::null(),
                    ptr::null(),
                    0,
                )
            })
        };
        if raw.is_null() {
            return 0;
        }
        let result = QueryResult(raw);
        if matches!(ffi::PQresultStatus(raw), 0 | 5..=7) {
            return 0;
        }
        let result_key = store.key();
        store.result_connections.insert(result_key, key);
        store.results.insert(result_key, result);
        result_key
    })
}

/// Returns the number of tuples or minus one for a closed result.
#[no_mangle]
pub extern "C" fn elephc_pg_rows(key: i64) -> i64 {
    HANDLES.with_borrow(|s| {
        s.results
            .get(&key)
            .map_or(-1, |r| unsafe { ffi::PQntuples(r.0).into() })
    })
}

/// Returns the number of fields or minus one for a closed result.
#[no_mangle]
pub extern "C" fn elephc_pg_fields(key: i64) -> i64 {
    HANDLES.with_borrow(|s| {
        s.results
            .get(&key)
            .map_or(-1, |r| unsafe { ffi::PQnfields(r.0).into() })
    })
}

/// Reads the column name. PHP copies the borrowed string before returning.
#[no_mangle]
pub extern "C" fn elephc_pg_field_name(key: i64, field: i64) -> *const c_char {
    HANDLES.with_borrow(|s| {
        s.results.get(&key).map_or(ptr::null(), |r| unsafe {
            if !(0..i64::from(ffi::PQnfields(r.0))).contains(&field) {
                return ptr::null();
            }
            ffi::PQfname(r.0, field as i32)
        })
    })
}

/// Reads a text-format cell preserving the distinction between NULL and empty.
#[no_mangle]
pub extern "C" fn elephc_pg_value(key: i64, row: i64, field: i64) -> *const c_char {
    HANDLES.with_borrow(|s| {
        s.results.get(&key).map_or(ptr::null(), |r| unsafe {
            if !(0..i64::from(ffi::PQntuples(r.0))).contains(&row)
                || !(0..i64::from(ffi::PQnfields(r.0))).contains(&field)
                || ffi::PQgetisnull(r.0, row as i32, field as i32) != 0
            {
                return ptr::null();
            }
            ffi::PQgetvalue(r.0, row as i32, field as i32)
        })
    })
}

// The crate's own test binary links no compiled runtime, so the memory-limit host symbols
// `pg_lo_read` charges through resolve to the contract crate's fake host.
#[cfg(test)]
elephc_memory_contract::test_host!();

#[cfg(test)]
mod tests {
    use super::*;

    /// Parameter framing distinguishes SQL NULL, empty strings and embedded delimiters.
    #[test]
    fn pgsql_parameter_frame_preserves_null_and_boundaries() {
        let values = parameters(b"-1:0:3:a:b").unwrap();
        assert_eq!(
            values,
            [
                None,
                Some(CString::default()),
                Some(CString::new("a:b").unwrap())
            ]
        );
        assert!(parameters(b"4:abc").is_none());
    }
}
