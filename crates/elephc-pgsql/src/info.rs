//! Purpose:
//! Implements libpq connection settings, result diagnostics and field metadata.
//!
//! Called from:
//! - The PHP pgsql metadata and prepared statement functions.
//!
//! Key details:
//! - Field names are cached per request. A miss queries the originating connection.
//! - Column and row indices are validated before conversion to libpq integers.

use super::*;
use ffi::{Connection as Conn, ResultSet as Res};
use std::ffi::{c_int, c_uint};

extern "C" {
    fn PQdb(c: Conn) -> *const c_char;
    fn PQport(c: Conn) -> *const c_char;
    fn PQhost(c: Conn) -> *const c_char;
    fn PQoptions(c: Conn) -> *const c_char;
    fn PQtty(c: Conn) -> *const c_char;
    fn PQprotocolVersion(c: Conn) -> c_int;
    fn PQtransactionStatus(c: Conn) -> c_int;
    pub(super) fn PQreset(c: Conn);
    fn PQclientEncoding(c: Conn) -> c_int;
    fn pg_encoding_to_char(id: c_int) -> *const c_char;
    fn PQsetClientEncoding(c: Conn, name: *const c_char) -> c_int;
    fn PQsetErrorVerbosity(c: Conn, verbosity: c_int) -> c_int;
    fn PQsetErrorContextVisibility(c: Conn, visibility: c_int) -> c_int;
    fn PQparameterStatus(c: Conn, name: *const c_char) -> *const c_char;
    fn PQchangePassword(c: Conn, user: *const c_char, password: *const c_char) -> Res;
    fn PQprepare(
        c: Conn,
        name: *const c_char,
        sql: *const c_char,
        n: c_int,
        types: *const c_uint,
    ) -> Res;
    fn PQexecPrepared(
        c: Conn,
        name: *const c_char,
        n: c_int,
        values: *const *const c_char,
        len: *const c_int,
        formats: *const c_int,
        format: c_int,
    ) -> Res;
    fn PQclosePrepared(c: Conn, name: *const c_char) -> Res;
    fn PQresultErrorMessage(r: Res) -> *const c_char;
    fn PQresultErrorField(r: Res, code: c_int) -> *const c_char;
    fn PQresultMemorySize(r: Res) -> usize;
    fn PQcmdStatus(r: Res) -> *const c_char;
    fn PQcmdTuples(r: Res) -> *const c_char;
    fn PQoidValue(r: Res) -> c_uint;
    fn PQfnumber(r: Res, name: *const c_char) -> c_int;
    fn PQftype(r: Res, n: c_int) -> c_uint;
    fn PQfsize(r: Res, n: c_int) -> c_int;
    fn PQftable(r: Res, n: c_int) -> c_uint;
    fn PQgetlength(r: Res, row: c_int, col: c_int) -> c_int;
}

thread_local! { static SCRATCH: RefCell<CString> = RefCell::default(); }

/// Preserves a returned cell's bytes after the temporary PGresult is freed.
fn remember(text: &CStr) -> *const c_char {
    SCRATCH.with_borrow_mut(|buf| {
        *buf = text.to_owned();
        buf.as_ptr()
    })
}

/// Runs a metadata query and keeps nonempty tuple results alive for the caller.
unsafe fn query_rows(conn: Conn, sql: &CStr) -> Option<QueryResult> {
    if discard_pending(conn) < 0 {
        return None;
    }
    let raw = hooks().timed(|| ffi::PQexec(conn, sql.as_ptr()));
    if raw.is_null() {
        return None;
    }
    let result = QueryResult(raw);
    (ffi::PQresultStatus(raw) == 2 && ffi::PQntuples(raw) > 0).then_some(result)
}

/// Copies the first cell before releasing the temporary result.
unsafe fn scalar(conn: Conn, sql: &CStr) -> *const c_char {
    query_rows(conn, sql).map_or(ptr::null(), |r| {
        remember(CStr::from_ptr(ffi::PQgetvalue(r.0, 0, 0)))
    })
}

/// PHP loads every type on a type miss, but only the requested table on a table miss.
unsafe fn field_name(s: &mut Handles, key: i64, oid: c_uint, is_type: bool) -> *const c_char {
    let names = if is_type { &mut s.field_types } else { &mut s.field_tables };
    if let Some(name) = names.get(&oid) {
        return remember(name);
    }
    let Some(conn) = s.result_connections.get(&key).and_then(|id| s.connections.get(id)) else {
        return ptr::null();
    };
    let table_query;
    let sql = if is_type {
        c"SELECT oid, typname FROM pg_catalog.pg_type"
    } else {
        table_query = CString::new(format!("SELECT oid, relname FROM pg_catalog.pg_class WHERE oid={oid}")).unwrap();
        &table_query
    };
    let Some(result) = query_rows(conn.0, sql) else {
        return ptr::null();
    };
    for row in 0..ffi::PQntuples(result.0) {
        let id = CStr::from_ptr(ffi::PQgetvalue(result.0, row, 0));
        if let Some(id) = id.to_str().ok().and_then(|v| v.parse::<c_uint>().ok()) {
            let name = CStr::from_ptr(ffi::PQgetvalue(result.0, row, 1));
            names.insert(id, name.to_owned());
        }
    }
    names.get(&oid).map_or(ptr::null(), |name| remember(name))
}

/// Returns named connection details, including session parameters and JIT settings.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_conn_text(
    key: i64,
    operation: *const c_char,
    arg: *const c_char,
) -> *const c_char {
    HANDLES.with_borrow(|s| {
        let Some(conn) = s.connections.get(&key) else {
            return ptr::null();
        };
        let c = conn.0;
        match CStr::from_ptr(operation).to_bytes() {
            b"dbname" => PQdb(c),
            b"port" => PQport(c),
            b"host" => PQhost(c),
            b"options" => PQoptions(c),
            b"tty" => PQtty(c),
            b"client_encoding" => pg_encoding_to_char(PQclientEncoding(c)),
            b"parameter_status" => PQparameterStatus(c, arg),
            b"jit" => scalar(c, c"SHOW jit"),
            b"jit_provider" => scalar(c, c"SHOW jit_provider"),
            _ => ptr::null(),
        }
    })
}

/// Reads or changes a libpq setting, or checks and recovers a closed connection.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_conn_int(
    key: i64,
    op: *const c_char,
    arg: i64,
    text: *const c_char,
) -> i64 {
    HANDLES.with_borrow(|s| {
        let Some(conn) = s.connections.get(&key) else {
            return -1;
        };
        let c = conn.0;
        match CStr::from_ptr(op).to_bytes() {
            b"connection_status" => ffi::PQstatus(c).into(),
            b"transaction_status" => PQtransactionStatus(c).into(),
            b"protocol" => PQprotocolVersion(c).into(),
            b"set_error_verbosity" => PQsetErrorVerbosity(c, arg as i32).into(),
            b"set_error_context_visibility" => PQsetErrorContextVisibility(c, arg as i32).into(),
            b"set_client_encoding" => hooks().timed(|| PQsetClientEncoding(c, text)).into(),
            b"connection_reset" => {
                hooks().timed(|| PQreset(c));
                i64::from(ffi::PQstatus(c) == 0)
            }
            b"ping" => {
                scalar(c, c"SELECT 1");
                if ffi::PQstatus(c) != 0 {
                    hooks().timed(|| PQreset(c));
                }
                i64::from(ffi::PQstatus(c) == 0)
            }
            _ => -1,
        }
    })
}

/// Changes a password using libpq's parameter-safe password operation.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_change_password(
    key: i64,
    user: *const c_char,
    password: *const c_char,
) -> i64 {
    HANDLES.with_borrow(|s| {
        let Some(conn) = s.connections.get(&key) else {
            return 0;
        };
        let raw = hooks().timed(|| PQchangePassword(conn.0, user, password));
        if raw.is_null() {
            return 0;
        }
        i64::from(ffi::PQresultStatus(QueryResult(raw).0) == 1)
    })
}

/// Discards pending results while preserving any COPY protocol exchange.
/// libpq reports the same COPY status until the caller finishes the transfer.
pub(super) unsafe fn discard_pending(conn: Conn) -> i64 {
    let mut discarded = false;
    loop {
        let result = hooks().timed(|| ffi::PQgetResult(conn));
        if result.is_null() {
            return i64::from(discarded);
        }
        let status = ffi::PQresultStatus(result);
        ffi::PQclear(result);
        if matches!(status, 3 | 4 | 8) {
            return -2;
        }
        discarded = true;
    }
}

/// Prepares a synchronous command without changing an active COPY's blocking mode.
#[no_mangle]
pub extern "C" fn elephc_pg_sync_ready(key: i64) -> i64 {
    HANDLES.with_borrow(|handles| {
        let Some(conn) = handles.connections.get(&key) else {
            return -1;
        };
        unsafe {
            let pending = discard_pending(conn.0);
            if pending >= 0 && ffi::PQsetnonblocking(conn.0, 0) != 0 {
                return -1;
            }
            pending
        }
    })
}

/// Prepares, executes or closes a named PostgreSQL statement. Parameter buffers
/// are owned by this stack frame until libpq returns.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_statement(
    key: i64,
    operation: *const c_char,
    name: *const c_char,
    data: *const c_char,
) -> i64 {
    HANDLES.with_borrow_mut(|s| {
        let Some(conn) = s.connections.get(&key) else {
            return 0;
        };
        let c = conn.0;
        let monitor = hooks();
        monitor.note_operation();
        let raw = match CStr::from_ptr(operation).to_bytes() {
            b"prepare" => super::session::run_query(c, || PQprepare(c, name, data, 0, ptr::null())),
            b"execute" => {
                let Some(params) = parameters(CStr::from_ptr(data).to_bytes()) else {
                    return 0;
                };
                let values: Vec<_> = params
                    .iter()
                    .map(|v| v.as_ref().map_or(ptr::null(), |s| s.as_ptr()))
                    .collect();
                let Ok(n) = c_int::try_from(values.len()) else {
                    return 0;
                };
                super::session::run_query(c, || {
                    PQexecPrepared(c, name, n, values.as_ptr(), ptr::null(), ptr::null(), 0)
                })
            }
            b"close_stmt" => monitor.timed(|| PQclosePrepared(c, name)),
            _ => return 0,
        };
        if raw.is_null() {
            return 0;
        }
        let r = QueryResult(raw);
        if matches!(ffi::PQresultStatus(raw), 0 | 5..=7) {
            return 0;
        }
        let id = s.key();
        s.results.insert(id, r);
        s.result_connections.insert(id, key);
        id
    })
}

/// Returns integral result metadata and field lengths from a buffered PGresult.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_result_int(
    key: i64,
    op: *const c_char,
    row: i64,
    field: i64,
    name: *const c_char,
) -> i64 {
    HANDLES.with_borrow(|s| {
        let Some(r) = s.results.get(&key) else {
            return -1;
        };
        let r = r.0;
        match CStr::from_ptr(op).to_bytes() {
            b"result_status" => ffi::PQresultStatus(r).into(),
            b"affected_rows" => CStr::from_ptr(PQcmdTuples(r))
                .to_str()
                .ok()
                .and_then(|s| s.parse().ok())
                .unwrap_or(0),
            b"result_memory_size" => PQresultMemorySize(r) as i64,
            b"last_oid" => PQoidValue(r).into(),
            b"field_num" => PQfnumber(r, name).into(),
            _ if !(0..i64::from(ffi::PQnfields(r))).contains(&field) => -1,
            b"field_type_oid" => PQftype(r, field as i32).into(),
            b"field_table" => PQftable(r, field as i32).into(),
            b"field_size" => PQfsize(r, field as i32).into(),
            _ if !(0..i64::from(ffi::PQntuples(r))).contains(&row) => -1,
            b"field_prtlen" => PQgetlength(r, row as i32, field as i32).into(),
            b"field_is_null" => ffi::PQgetisnull(r, row as i32, field as i32).into(),
            _ => -1,
        }
    })
}

/// Returns command status, diagnostic fields and catalog names for a field's OID.
#[no_mangle]
pub unsafe extern "C" fn elephc_pg_result_text(
    key: i64,
    op: *const c_char,
    field: i64,
) -> *const c_char {
    HANDLES.with_borrow_mut(|s| {
        let Some(r) = s.results.get(&key) else {
            return ptr::null();
        };
        let r = r.0;
        let op = CStr::from_ptr(op).to_bytes();
        match op {
            b"result_status" => PQcmdStatus(r),
            b"result_error" => PQresultErrorMessage(r),
            b"result_error_field" => PQresultErrorField(r, field as i32),
            b"field_type" | b"field_table"
                if (0..i64::from(ffi::PQnfields(r))).contains(&field) =>
            {
                let is_type = op == b"field_type";
                let oid = if is_type { PQftype(r, field as i32) } else { PQftable(r, field as i32) };
                field_name(s, key, oid, is_type)
            }
            _ => ptr::null(),
        }
    })
}
