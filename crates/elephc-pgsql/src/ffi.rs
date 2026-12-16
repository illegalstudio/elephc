//! Purpose:
//! Declares the public libpq ABI used by PostgreSQL's procedural PHP functions.
//!
//! Called from:
//! - The bridge's connection and result operations.
//!
//! Key details:
//! - Elephc supplies the managed client archive at final program link time.

use std::ffi::{c_char, c_int, c_void};

/// Opaque PostgreSQL connection.
pub type Connection = *mut c_void;
/// Opaque PostgreSQL query result.
pub type ResultSet = *mut c_void;

extern "C" {
    pub fn PQconnectdb(info: *const c_char) -> Connection;
    pub fn PQconnectStart(info: *const c_char) -> Connection;
    pub fn PQconnectPoll(conn: Connection) -> c_int;
    pub fn PQstatus(conn: Connection) -> c_int;
    pub fn PQfinish(conn: Connection);
    pub fn PQerrorMessage(conn: Connection) -> *const c_char;
    pub fn PQsetnonblocking(conn: Connection, enabled: c_int) -> c_int;
    pub fn PQgetResult(conn: Connection) -> ResultSet;
    pub fn PQexec(conn: Connection, query: *const c_char) -> ResultSet;
    pub fn PQexecParams(
        conn: Connection,
        query: *const c_char,
        count: c_int,
        types: *const u32,
        values: *const *const c_char,
        lengths: *const c_int,
        formats: *const c_int,
        format: c_int,
    ) -> ResultSet;
    pub fn PQclear(result: ResultSet);
    pub fn PQresultStatus(result: ResultSet) -> c_int;
    pub fn PQntuples(result: ResultSet) -> c_int;
    pub fn PQnfields(result: ResultSet) -> c_int;
    pub fn PQfname(result: ResultSet, column: c_int) -> *const c_char;
    pub fn PQgetisnull(result: ResultSet, row: c_int, column: c_int) -> c_int;
    pub fn PQgetvalue(result: ResultSet, row: c_int, column: c_int) -> *const c_char;
}
