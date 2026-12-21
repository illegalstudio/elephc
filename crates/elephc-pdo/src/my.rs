//! Purpose:
//! The MySQL / MariaDB driver for the elephc PDO bridge. Connects with the
//! synchronous, pure-Rust `mysql` client (no system libmysqlclient), so compiled
//! PHP binaries stay standalone and talk to a running MySQL/MariaDB server over
//! the network.
//!
//! Called from:
//! - `crate::lib`'s `elephc_pdo_*` C-ABI functions, after matching the
//!   connection/statement's driver to `Conn::Mysql` / `Stmt::Mysql`.
//!
//! Key details:
//! - MySQL placeholders are positional `?`. PDO `:name` placeholders are rewritten
//!   to `?` at prepare time, with a per-`?` `order` recording which bound slot
//!   feeds it, so a `:name` used several times binds the same value to each `?`.
//!   A scanner skips `--`/`#`/`/* */` comments and `'…'`/`"…"`/`` `…` `` quoted
//!   regions (all with their driver-correct escape rules, string literals
//!   following the connection's live `NO_BACKSLASH_ESCAPES` `sql_mode`) so a
//!   `?`/`:name` inside any of those is never mistaken for a real placeholder,
//!   and the scanner's placeholder count always agrees with the server's own.
//!   PDO forbids mixing `?` and `:name` in one statement; `prepare()` rejects the
//!   mix with `HY093` before ever asking the server to prepare it.
//! - A statement is prepared server-side for column metadata, then executed
//!   lazily on the first `step()`. Buffered statements retain typed `Cell` rows;
//!   unbuffered statements move the client into a demand worker and retain only
//!   the current row, while preserving multiple result-set boundaries.
//! - Bound values cross the wire as their native `mysql::Value` (ints, doubles,
//!   text bytes); the server coerces text to the column type, so — unlike the
//!   PostgreSQL driver — no per-parameter type inference is needed.

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{Error as IoError, ErrorKind, Write};
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::Duration;

use crate::sqlbytes::lossy;
use mysql::consts::{CapabilityFlags, ColumnFlags, ColumnType};
use mysql::prelude::Queryable;
use mysql::{Column, Conn, LocalInfileHandler, OptsBuilder, QueryResult, Statement, Value};

#[cfg(feature = "mysql-tls")]
mod tls;

/// One materialized column value, already decoded to a PHP-friendly scalar.
pub enum Cell {
    Null,
    Int(i64),
    Float(f64),
    Text(String),
    Bytes(Vec<u8>),
}

/// A pending bound parameter value, converted to a `mysql::Value` at execute time.
#[derive(Clone)]
pub enum Bind {
    Null,
    Int(i64),
    Float(f64),
    /// Text bytes exactly as PHP supplied them: they need not be valid UTF-8 (a
    /// gbk or sjis string on a matching connection charset).
    Text(Vec<u8>),
    /// Text rendered with MySQL's national-character `N'…'` introducer on the
    /// emulated-prepare path (`PDO::PARAM_STR_NATL`). Native prepares send the
    /// same byte payload as ordinary text and let the server type the parameter.
    NationalText(Vec<u8>),
    /// Raw bytes, sent as-is (rather than through a lossy UTF-8 `String`) so a
    /// BLOB-style parameter round-trips embedded NUL bytes and arbitrary binary
    /// content unchanged.
    Bytes(Vec<u8>),
}

/// How a result column's MySQL type should render as text — the temporal types
/// need their own formatting; everything else decodes directly from the value.
/// `PartialEq`/`Debug` are only needed for the unit test asserting the BIT/
/// GEOMETRY classification below; deriving them unconditionally is simpler
/// than gating and costs nothing (both are trivial, non-`pub` derives).
#[derive(Clone, Copy, PartialEq, Debug)]
enum ColKind {
    Binary,
    Date,
    DateTime,
    Time,
    Other,
}

/// The `character_set` value MySQL uses for the special `binary` pseudo-collation
/// (collation id 63, `binary` charset): a `VARBINARY`/`BINARY` column always
/// reports this character set regardless of the connection's own charset, and it
/// is the ONLY signal that distinguishes those columns from `VARCHAR`/`CHAR` —
/// both pairs share the same wire `ColumnType` (`MYSQL_TYPE_VAR_STRING` /
/// `MYSQL_TYPE_STRING`).
const MYSQL_BINARY_CHARSET: u16 = 63;

/// The connect timeout applied when neither the DSN nor `PDO::ATTR_TIMEOUT`
/// supplies one (F-CORE-10). php-src's mysql handle factory reads
/// `connect_timeout = pdo_attr_lval(driver_options, PDO_ATTR_TIMEOUT, 30)`
/// (`mysql_driver.c:755`) and unconditionally feeds it to
/// `mysql_options(MYSQL_OPT_CONNECT_TIMEOUT, …)` (`mysql_driver.c:784`) — the 30 s
/// bound is ALWAYS in force, and `ATTR_TIMEOUT` only *changes* its value, never
/// removes it. Without this default, a plain `mysql:` connection to a black-holed
/// host fell back on the OS TCP timeout and could hang for minutes where real PHP
/// gives up after 30 s.
const DEFAULT_CONNECT_TIMEOUT_SECS: u64 = 30;

/// Connection-time pdo_mysql options packed by the generated PDO prelude.
#[derive(Debug, Clone)]
struct MyDriverOptions {
    local_infile: bool,
    local_infile_directory: Option<PathBuf>,
    compress: bool,
    ignore_space: bool,
    multi_statements: bool,
    buffered_query: bool,
    ssl_ca_path: Option<PathBuf>,
    ssl_cipher: Option<String>,
    server_public_key: Option<PathBuf>,
    /// Socket read/write timeout in seconds (mysqli's `MYSQLI_OPT_READ_TIMEOUT`).
    io_timeout_secs: Option<u64>,
    /// Whether the handshake requests `CLIENT_MULTI_STATEMENTS`. PDO keeps it; a mysqli link
    /// connects without it (unless `MYSQLI_CLIENT_MULTI_STATEMENTS`), like mysqlnd, and
    /// toggles the server option around `multi_query()`.
    handshake_multi_statements: bool,
    /// Whether the handshake negotiates MariaDB's extended capabilities (mysqli: no, like
    /// mysqlnd).
    mariadb_extensions: bool,
    /// Whether native prepares go through the client's statement cache. mysqli: no, like
    /// mysqlnd — every prepare() reaches the server and finalize sends COM_STMT_CLOSE.
    stmt_cache: bool,
    /// Whether streaming statements stop at result-set boundaries (mysqli).
    lazy_rowsets: bool,
}

impl Default for MyDriverOptions {
    /// Returns php-src/mysqlnd's default connection-option state.
    fn default() -> Self {
        Self {
            local_infile: false,
            local_infile_directory: None,
            compress: false,
            ignore_space: false,
            multi_statements: true,
            buffered_query: true,
            ssl_ca_path: None,
            ssl_cipher: None,
            server_public_key: None,
            handshake_multi_statements: true,
            mariadb_extensions: true,
            stmt_cache: true,
            lazy_rowsets: false,
            io_timeout_secs: None,
        }
    }
}

impl ColKind {
    /// Classifies a MySQL column into the text-rendering bucket the decoder
    /// needs (date-only, date+time, time-of-day, or value-driven).
    ///
    /// `MYSQL_TYPE_BIT` and `MYSQL_TYPE_GEOMETRY` (P0-D) are routed through
    /// `Binary` alongside the BLOB types: both carry arbitrary non-UTF-8 bytes
    /// (a `BIT(8)` column's high-bit values, WKB-encoded geometry), and without
    /// this, `decode_value` would run them through the lossy
    /// `String::from_utf8_lossy` path used for `Other`, corrupting the bytes
    /// into U+FFFD replacement characters. This matches php-src's mysqlnd,
    /// which returns both types as raw (binary-string) bytes.
    ///
    /// `VARBINARY`/`BINARY` (P1) arrive on the wire as the exact same
    /// `ColumnType` as `VARCHAR`/`CHAR` (`MYSQL_TYPE_VAR_STRING`/
    /// `MYSQL_TYPE_STRING` respectively) — `ColumnType` alone cannot tell them
    /// apart. The one distinguishing signal is the column's character set: a
    /// `VARBINARY`/`BINARY` column is always tagged with charset 63 (the
    /// `binary` collation), while a real `VARCHAR`/`CHAR` carries the
    /// connection's text charset (e.g. utf8mb4 = 45/46/224...). Without this,
    /// those columns fell to `Other` and every non-UTF-8 byte they held was
    /// silently replaced with U+FFFD by the lossy decode path — matching
    /// php-src's mysqlnd, which also keys off the charset-63 marker to return
    /// `VARBINARY`/`BINARY` as raw bytes.
    fn from_column(col: &Column) -> ColKind {
        match col.column_type() {
            ColumnType::MYSQL_TYPE_TINY_BLOB
            | ColumnType::MYSQL_TYPE_BLOB
            | ColumnType::MYSQL_TYPE_MEDIUM_BLOB
            | ColumnType::MYSQL_TYPE_LONG_BLOB
            | ColumnType::MYSQL_TYPE_BIT
            | ColumnType::MYSQL_TYPE_GEOMETRY => ColKind::Binary,
            ColumnType::MYSQL_TYPE_VAR_STRING | ColumnType::MYSQL_TYPE_STRING
                if col.character_set() == MYSQL_BINARY_CHARSET =>
            {
                ColKind::Binary
            }
            ColumnType::MYSQL_TYPE_DATE | ColumnType::MYSQL_TYPE_NEWDATE => ColKind::Date,
            ColumnType::MYSQL_TYPE_DATETIME
            | ColumnType::MYSQL_TYPE_DATETIME2
            | ColumnType::MYSQL_TYPE_TIMESTAMP
            | ColumnType::MYSQL_TYPE_TIMESTAMP2 => ColKind::DateTime,
            ColumnType::MYSQL_TYPE_TIME | ColumnType::MYSQL_TYPE_TIME2 => ColKind::Time,
            _ => ColKind::Other,
        }
    }
}

/// Returns a MySQL result column's PDO-visible name, optionally prefixed with
/// the protocol table label for `PDO::ATTR_FETCH_TABLE_NAMES`.
fn column_display_name(column: &Column, fetch_table_names: bool) -> String {
    if fetch_table_names {
        format!("{}.{}", column.table_str(), column.name_str())
    } else {
        column.name_str().into_owned()
    }
}

/// MySQL's own name for a wire column type — the `native_type` key of
/// `PDOStatement::getColumnMeta()` (F-MY-08).
///
/// The strings are php-src's verbatim, produced by `type_to_name_native`
/// (`ext/pdo_mysql/mysql_statement.c:716-770`), whose
/// `PDO_MYSQL_NATIVE_TYPE_NAME(x)` macro stringifies the `MYSQL_TYPE_` suffix —
/// hence the ones no one would guess from the SQL keyword: an `INT` column is
/// `LONG`, a `TINYINT` is `TINY`, a `BIGINT` is `LONGLONG`, a `MEDIUMINT` is
/// `INT24`, a `VARCHAR` is `VAR_STRING`, a `CHAR` is `STRING`, and a modern
/// `DECIMAL` is `NEWDECIMAL` (`DECIMAL` is only the pre-5.0 legacy type).
///
/// Returns `""` for a type php-src's switch has no case for (its `default: return
/// NULL`, which makes `pdo_mysql_stmt_col_meta` OMIT the `native_type` key
/// entirely — `mysql_statement.c:812-815`). That covers the `mysql` crate's
/// `MYSQL_TYPE_VARCHAR` (a server-internal type never sent on the wire),
/// `MYSQL_TYPE_TIMESTAMP2`/`DATETIME2`/`TIME2` (likewise internal — the wire
/// carries the plain `TIMESTAMP`/`DATETIME`/`TIME` codes), `MYSQL_TYPE_TYPED_ARRAY`
/// (replication-only) and `MYSQL_TYPE_UNKNOWN`. php-src also names `VECTOR`
/// (MySQL 9), but the `mysql` crate's `ColumnType` has no such variant to match on.
/// The empty string is the bridge's neutral "no metadata" value, so the caller
/// treats those exactly as php-src does: no `native_type` at all.
fn native_type_name(t: ColumnType) -> &'static str {
    match t {
        ColumnType::MYSQL_TYPE_STRING => "STRING",
        ColumnType::MYSQL_TYPE_VAR_STRING => "VAR_STRING",
        ColumnType::MYSQL_TYPE_TINY => "TINY",
        ColumnType::MYSQL_TYPE_BIT => "BIT",
        ColumnType::MYSQL_TYPE_SHORT => "SHORT",
        ColumnType::MYSQL_TYPE_LONG => "LONG",
        ColumnType::MYSQL_TYPE_LONGLONG => "LONGLONG",
        ColumnType::MYSQL_TYPE_INT24 => "INT24",
        ColumnType::MYSQL_TYPE_FLOAT => "FLOAT",
        ColumnType::MYSQL_TYPE_DOUBLE => "DOUBLE",
        ColumnType::MYSQL_TYPE_DECIMAL => "DECIMAL",
        ColumnType::MYSQL_TYPE_NEWDECIMAL => "NEWDECIMAL",
        ColumnType::MYSQL_TYPE_GEOMETRY => "GEOMETRY",
        ColumnType::MYSQL_TYPE_TIMESTAMP => "TIMESTAMP",
        ColumnType::MYSQL_TYPE_YEAR => "YEAR",
        ColumnType::MYSQL_TYPE_SET => "SET",
        ColumnType::MYSQL_TYPE_ENUM => "ENUM",
        ColumnType::MYSQL_TYPE_DATE => "DATE",
        ColumnType::MYSQL_TYPE_NEWDATE => "NEWDATE",
        ColumnType::MYSQL_TYPE_JSON => "JSON",
        ColumnType::MYSQL_TYPE_TIME => "TIME",
        ColumnType::MYSQL_TYPE_DATETIME => "DATETIME",
        ColumnType::MYSQL_TYPE_TINY_BLOB => "TINY_BLOB",
        ColumnType::MYSQL_TYPE_MEDIUM_BLOB => "MEDIUM_BLOB",
        ColumnType::MYSQL_TYPE_LONG_BLOB => "LONG_BLOB",
        ColumnType::MYSQL_TYPE_BLOB => "BLOB",
        ColumnType::MYSQL_TYPE_NULL => "NULL",
        // php-src's `default: return NULL` — see the doc comment. A wildcard (not
        // the remaining variants spelled out) so a `mysql` crate bump that adds a
        // wire type keeps compiling into this same php-src-faithful "omit the key".
        _ => "",
    }
}

/// Reads wire statistic `which` (an index into `mysql::IO_STAT_NAMES`, mysqlnd's own
/// statistic keys) from a set of wire traffic counters; `0` for any other selector.
pub fn io_counter(counters: &mysql::IoCounters, which: i64) -> i64 {
    usize::try_from(which)
        .map(|index| i64::try_from(counters.get(index)).unwrap_or(i64::MAX))
        .unwrap_or(0)
}

/// The linked pure-Rust MySQL client's implementation/version string, reported as
/// PDO's client version and as mysqli's `client_info` / `mysqli_get_client_info()`.
pub const MYSQL_CLIENT_INFO: &str = "mysql 28.0.4";

/// A live MySQL/MariaDB connection plus the last operation's bookkeeping that PDO
/// reads back (`rowCount`, `lastInsertId`, `errorCode`/`errorInfo`).
pub struct MyConn {
    conn: MyClientSlot,
    /// The client's wire traffic counters (patched `mysql` crate), shared so mysqli's
    /// `get_connection_stats()` reads them even while an async worker owns the client.
    io_counters: std::sync::Arc<mysql::IoCounters>,
    /// Transport description returned by `PDO::ATTR_CONNECTION_STATUS`, captured
    /// from the resolved connection options in php-src's `mysql_get_host_info()`
    /// shape (`"host via TCP/IP"` or `"Localhost via UNIX socket"`).
    pub host_info: String,
    pub changes: i64,
    pub errmsg: String,
    pub errcode: i64,
    /// 5-char SQLSTATE for the connection's last operation, taken from the ERR
    /// packet's SQLSTATE marker (`mysql::error::MySqlError::state`, which the
    /// client already parses from the wire protocol's `#`-prefixed field).
    /// "00000" on success; "HY000" for a transport/protocol error that carries no
    /// SQL error (not a `MySqlError`).
    pub sqlstate: String,
    /// The most recent non-zero AUTO_INCREMENT id, kept sticky across later
    /// non-INSERT statements (which would otherwise reset the protocol field) to
    /// match `PDO::lastInsertId()`. Stored as `u64` (P2-2's sibling gap): a
    /// `BIGINT UNSIGNED` AUTO_INCREMENT id can exceed `i64::MAX`, and casting at
    /// storage time would wrap it negative before either accessor ever runs.
    pub last_id: u64,
    /// Current session autocommit mode, kept in sync with `SET autocommit` for
    /// `PDO::ATTR_AUTOCOMMIT` reads and idempotent writes.
    pub autocommit: bool,
    /// Whether result column names are prefixed with their MySQL table name.
    pub fetch_table_names: bool,
    /// Default result buffering mode snapshotted by newly prepared statements.
    pub buffered_query: bool,
    /// Whether client-side execution accepts more than one SQL statement.
    pub multi_statements: bool,
    /// Whether streaming statements stop at result-set boundaries (mysqli).
    pub lazy_rowsets: bool,
    /// Whether finalizing a native statement sends COM_STMT_CLOSE (no statement cache).
    pub closes_statements: bool,
    /// Whether an unbuffered statement still has unread rows.
    pub unbuffered_active: bool,
    /// Warning count from the final OK/EOF packet of the last completed operation.
    pub warning_count: u16,
    /// Best available live transaction state, updated after every successful
    /// bridge-owned command including raw `PDO::exec("BEGIN")` control SQL.
    pub in_transaction: bool,
    /// Live session charset name, tracked without a round-trip: seeded from the
    /// handshake (utf8mb4) or the DSN `charset=`/init `SET NAMES`, and updated
    /// whenever a `SET NAMES` runs on the connection. Read by the mysqli
    /// surface's charset-aware escaping so it is never fooled into treating a
    /// multibyte session as utf8mb4 (the pre-fix vulnerability). A pooled
    /// persistent connection carries its last charset, so reuse is correct.
    current_charset: String,
    /// The charset mysqlnd's own bookkeeping holds: the name `set_charset()` (or
    /// `MYSQLI_SET_CHARSET_NAME`) last chose, `None` for the handshake's. Unlike
    /// `current_charset` it ignores raw `SET NAMES` SQL, as mysqlnd does; `change_user()`
    /// announces its collation so the re-authenticated session keeps it.
    api_charset: Option<String>,
    /// Handshake version cached while an unbuffered worker temporarily owns `Conn`.
    server_version: (u16, u16, u16),
    /// Worker currently owning the client for a demand-driven result stream.
    active_stream: Option<MyActiveStream>,
    /// Monotonic identity used to reject stale statement stream handles.
    next_stream_id: u64,
    /// MYSQLI_ASYNC query in flight on a worker thread, owning the client meanwhile.
    async_query: Option<MyAsyncQuery>,
    /// The socket of the client while a stream or async worker owns it, so closing the
    /// link can shut the transport down instead of waiting for the worker to drain.
    #[cfg(unix)]
    worker_socket: Option<std::os::unix::io::RawFd>,
    /// Whether a transport error (lost connection, read timeout) ended this session: like
    /// mysqlnd's `CONN_QUIT_SENT`, an async send then fails at once without traffic.
    lost: bool,
}

/// A live MySQL prepared statement and its buffered or demand-driven result.
pub struct MyStmt {
    pub conn_id: i64,
    /// Original SQL used for transaction-state bookkeeping and diagnostics.
    query_string: String,
    statement: Option<Statement>,
    /// Placeholder-translated SQL retained for the text-protocol emulated path.
    emulated_sql: Option<Vec<u8>>,
    /// Most recent client-rendered SQL, exposed by `debugDumpParams()`.
    pub sent_sql: String,
    /// Maps a bare named placeholder (`name` from `:name`) to its 1-based slot.
    named_map: HashMap<String, i64>,
    /// For each `?` in source order, the 1-based bound slot that feeds it. Repeats
    /// for a reused named placeholder; `[1, 2, …]` for plain positional `?`.
    order: Vec<i64>,
    /// Bound values, indexed by 0-based slot (`slot 1` → index 0).
    binds: Vec<Bind>,
    /// Whether each slot was explicitly supplied for the current execution.
    bound: Vec<bool>,
    /// Result column names, available from the prepare (before execution).
    col_names: Vec<String>,
    /// Result column kinds, parallel to `col_names`, for temporal text rendering.
    col_kinds: Vec<ColKind>,
    /// Raw MySQL wire types, parallel to `col_names` (F-MY-08). Kept alongside the
    /// coarser `col_kinds` because `getColumnMeta`'s `native_type` reports the
    /// server's OWN type name (`VAR_STRING`, `NEWDECIMAL`, `LONGLONG`, …), a
    /// distinction `ColKind` deliberately collapses — every non-temporal,
    /// non-binary type lands in `ColKind::Other`. Refreshed from the live result
    /// on execute, like `col_names`/`col_kinds`, so a `CALL`'s columns (unknown at
    /// prepare time — see `execute`) get real names rather than none.
    col_types: Vec<ColumnType>,
    /// Native table label parallel to `col_names` for `getColumnMeta()`.
    col_tables: Vec<String>,
    /// Raw MySQL field flags parallel to `col_names`.
    col_flags: Vec<ColumnFlags>,
    /// Declared maximum byte lengths parallel to `col_names`.
    col_lengths: Vec<u32>,
    /// Native decimal precision markers parallel to `col_names`.
    col_precisions: Vec<u8>,
    /// Buffered rows, or the single active row for an unbuffered stream.
    rows: Vec<Vec<Cell>>,
    /// Result sets after the active one, retained in wire order for
    /// `PDOStatement::nextRowset()`.
    remaining_rowsets: Vec<MyRowset>,
    /// The error of a later statement of a buffered batch (a MYSQLI_ASYNC `CALL` whose
    /// procedure fails after a first set), reported when `next_rowset()` reaches it.
    trailing_error: Option<mysql::Error>,
    /// The error that interrupted reading the active buffered set's rows, reported by
    /// `step()` once the rows read before it are consumed.
    pending_row_error: Option<mysql::Error>,
    /// A mysqli text query (`MyConn::prepare_text`): its SQL is sent exactly as written, with
    /// no placeholder interpolation.
    raw_text: bool,
    /// Current 0-based row index; `-1` before the first `step()`.
    cursor: isize,
    /// Whether the query has been executed yet.
    executed: bool,
    /// Whether the SQL text is a `CALL <procedure>(...)` invocation (P0-C). A
    /// stored procedure's real result shape (whether it `SELECT`s any rows at
    /// all, and how many columns) is only known once it actually runs —
    /// MySQL's `COM_STMT_PREPARE` always reports zero columns for a `CALL`,
    /// unlike a plain `SELECT`, whose column list is already known at prepare
    /// time. `column_count()` uses this flag to report a non-zero placeholder
    /// before execution instead of that genuine (but misleading) zero — see
    /// `column_count`'s doc comment for why that matters.
    is_call: bool,
    /// Snapshot of the connection's `ATTR_USE_BUFFERED_QUERY` mode.
    pub buffered: bool,
    /// Connection-owned demand stream used when buffering is disabled.
    stream_id: Option<u64>,
    /// mysqli: at a set boundary `step()` stops (the next set is read by
    /// `next_rowset()`), instead of PDO's eager advance.
    lazy_sets: bool,
    /// mysqli's `MYSQLI_STMT_ATTR_CURSOR_TYPE` for the next execution (`0` none, `1`
    /// `CURSOR_TYPE_READ_ONLY`).
    cursor_type: u8,
    /// The server-side cursor the last execution opened, if any.
    server_cursor: Option<MyServerCursor>,
}

/// A read-only cursor the server opened for a native statement: its rows stay on the
/// server and every `step()` reads the next one with `COM_STMT_FETCH`, so the link is free
/// for other commands in between, like mysqlnd's cursor statements.
struct MyServerCursor {
    /// The cursor's result metadata, which decodes the fetched binary rows.
    columns: Arc<[Column]>,
    /// Set once a fetch came back without a row: the cursor is exhausted.
    exhausted: bool,
    /// Set by `fetch_all()`: every remaining row is buffered in `rows` and `step()` walks
    /// them without further fetches.
    drained: bool,
}

impl Drop for MyConn {
    /// Stops any active row worker before the owning PDO connection is released.
    fn drop(&mut self) {
        self.finish_active_stream();
        self.finish_async();
    }
}

/// A MYSQLI_ASYNC query running on its own thread: the worker owns the client until the
/// result is reaped, and `done` is signalled (with the condvar) once the server answered.
struct MyAsyncQuery {
    /// SQL text, kept for transaction-state bookkeeping and the reaped statement.
    sql: Vec<u8>,
    /// The worker running the query, in the shape its result mode reads it.
    work: MyAsyncWork,
    /// Readiness flag + condvar the poller waits on.
    done: AsyncReady,
    /// The worker-owned client's socket, shut down when the connection closes with the
    /// query still pending so the worker's blocked read returns at once.
    #[cfg(unix)]
    socket: std::os::unix::io::RawFd,
}

/// Shuts down both directions of the socket `fd` without closing the descriptor, which
/// stays owned by its `Conn`: a read blocked on it returns at once and later writes fail
/// with an error (the standard library sends with `MSG_NOSIGNAL` / `SO_NOSIGPIPE`).
#[cfg(unix)]
fn shutdown_socket(fd: std::os::unix::io::RawFd) {
    use std::os::unix::io::FromRawFd;
    // SAFETY: `fd` is an open socket owned by a live `Conn` (the async worker returns it
    // only through the join below); ManuallyDrop keeps this view from closing it.
    let view = std::mem::ManuallyDrop::new(unsafe { std::net::TcpStream::from_raw_fd(fd) });
    let _ = view.shutdown(std::net::Shutdown::Both);
}

/// Readiness flag + condvar of an async query: set once its result can be reaped.
type AsyncReady = Arc<(Mutex<bool>, Condvar)>;

/// How a MYSQLI_ASYNC worker delivers its result.
enum MyAsyncWork {
    /// A demand-driven text-stream worker, for both result modes. It is ready once the first
    /// set's metadata (or the query's error) arrived, and reaping hands the live stream to
    /// the result: a MYSQLI_USE_RESULT result reads every row from the server on fetch, a
    /// MYSQLI_STORE_RESULT one buffers the current set when it is reaped. Later sets of a
    /// batch (a `CALL`) are read only by `next_result()`, like mysqlnd.
    Streaming {
        commands: mpsc::Sender<MyStreamCommand>,
        responses: mpsc::Receiver<MyStreamResponse>,
        worker: JoinHandle<()>,
    },
}

/// Marks an async query ready and wakes its pollers; idempotent.
fn signal_ready(ready: &AsyncReady) {
    let (flag, condvar) = &**ready;
    let mut done = flag.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    if !*done {
        *done = true;
        condvar.notify_all();
    }
}

/// Keeps the MySQL client optional while an unbuffered worker owns it.
struct MyClientSlot(Option<Conn>);

impl Deref for MyClientSlot {
    type Target = Conn;

    /// Borrows the connected client outside a demand-driven result stream.
    fn deref(&self) -> &Self::Target {
        self.0
            .as_ref()
            .expect("MySQL client is owned by an active unbuffered stream")
    }
}

impl DerefMut for MyClientSlot {
    /// Mutably borrows the connected client outside a demand-driven result stream.
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.0
            .as_mut()
            .expect("MySQL client is owned by an active unbuffered stream")
    }
}

/// Commands sent to the MySQL worker.
enum MyStreamCommand {
    Next,
    /// Advance to the next result set (read its header and metadata).
    NextSet,
    Close,
}

/// Responses emitted by a MySQL row-stream worker.
enum MyStreamResponse {
    /// A result set's header and metadata. For a column-less set (an OK packet) the
    /// worker also sends whether the server announced more sets and the packet's info
    /// string, since no row exchange will follow to carry them.
    Rowset(MyRowset, Option<bool>, String),
    Row(Vec<Cell>),
    /// The current set ended; `true` when the server announced more result sets.
    RowsetEnd(bool),
    Finished(Conn, u16),
    /// The command failed; the host records the error (marking the session lost on a
    /// transport error) and restores the client.
    Failed(Conn, mysql::Error),
}

/// Connection-owned control plane for one active MySQL result stream.
struct MyActiveStream {
    id: u64,
    commands: mpsc::Sender<MyStreamCommand>,
    responses: mpsc::Receiver<MyStreamResponse>,
    worker: Option<JoinHandle<()>>,
    /// Whether the set that last ended announced further result sets.
    more_sets: bool,
    /// Info string of the current set's OK packet (empty for a row-returning set),
    /// readable while the worker owns the client.
    info: String,
}

/// One fully materialized MySQL protocol result set.
struct MyRowset {
    /// Server-reported affected rows for an OK-packet result.
    affected: i64,
    /// AUTO_INCREMENT id reported by this result set, when present.
    last_id: Option<u64>,
    /// Column names for row-returning result sets.
    col_names: Vec<String>,
    /// Decoding kinds parallel to `col_names`.
    col_kinds: Vec<ColKind>,
    /// Raw wire types parallel to `col_names`.
    col_types: Vec<ColumnType>,
    /// Native table labels parallel to `col_names`.
    col_tables: Vec<String>,
    /// Raw field flags parallel to `col_names`.
    col_flags: Vec<ColumnFlags>,
    /// Declared maximum byte lengths parallel to `col_names`.
    col_lengths: Vec<u32>,
    /// Native decimal precision markers parallel to `col_names`.
    col_precisions: Vec<u8>,
    /// Decoded rows for this result set.
    rows: Vec<Vec<Cell>>,
    /// The error that interrupted reading this set's rows (a later set of a buffered batch):
    /// the set is still announced, and the error is reported when its rows are drained.
    row_error: Option<mysql::Error>,
}

impl MyRowset {
    /// An empty, column-less result set (a statement that produced no result at all).
    fn empty() -> Self {
        MyRowset {
            affected: 0,
            last_id: None,
            col_names: Vec::new(),
            col_kinds: Vec::new(),
            col_types: Vec::new(),
            col_tables: Vec::new(),
            col_flags: Vec::new(),
            col_lengths: Vec::new(),
            col_precisions: Vec::new(),
            rows: Vec::new(),
            row_error: None,
        }
    }

    /// Returns PDO's row count for this result set: buffered row count for a
    /// SELECT-like set, otherwise the server's affected-row count.
    fn row_count(&self) -> i64 {
        if self.col_names.is_empty() {
            self.affected
        } else {
            self.rows.len() as i64
        }
    }
}

/// Runs a text-protocol statement (or multi-statement batch) and buffers its result sets,
/// for buffered emulated statements (mysqli's buffered `query()` and PDO's).
///
/// The sets read before a failure are kept: a batch (or `CALL`) whose later statement fails
/// returns its earlier sets plus that error, which mysqlnd reports only when
/// `next_result()` / `nextRowset()` reaches it. A failure of the first statement returns no
/// sets.
fn collect_text_rowsets_until_error(
    client: &mut Conn,
    sql: Vec<u8>,
    fetch_table_names: bool,
) -> (Vec<MyRowset>, Option<mysql::Error>) {
    let mut result = match client.query_iter_bytes(&sql) {
        Ok(result) => result,
        Err(error) => return (Vec::new(), Some(error)),
    };
    let mut rowsets = Vec::new();
    while let Some(mut set) = result.iter() {
        // A statement whose header failed (an errored set) is the batch's error itself:
        // next_result() fails with it. Only a failure while reading a set's rows keeps
        // that set (below).
        if set.is_errored() {
            if let Some(Err(error)) = set.next() {
                return (rowsets, Some(error));
            }
        }
        let last_id = set.last_insert_id();
        let affected = set.affected_rows() as i64;
        let columns = set.columns();
        let columns: &[Column] = columns.as_ref();
        let col_names = columns
            .iter()
            .map(|column| column_display_name(column, fetch_table_names))
            .collect::<Vec<_>>();
        let col_kinds = columns.iter().map(ColKind::from_column).collect::<Vec<_>>();
        let col_types = columns
            .iter()
            .map(|column| column.column_type())
            .collect::<Vec<_>>();
        let col_tables = columns
            .iter()
            .map(|column| column.table_str().into_owned())
            .collect::<Vec<_>>();
        let col_flags = columns.iter().map(Column::flags).collect::<Vec<_>>();
        let col_lengths = columns
            .iter()
            .map(Column::column_length)
            .collect::<Vec<_>>();
        let col_precisions = columns.iter().map(Column::decimals).collect::<Vec<_>>();
        let mut rows = Vec::new();
        let mut row_error = None;
        for row in set.by_ref() {
            match row {
                Ok(row) => rows.push(decode_row(row.unwrap(), &col_kinds)),
                // A failure in the first set fails the whole operation. A later set is
                // still announced (next_result() advances to it, like mysqlnd) and keeps
                // the error for the read of its rows; the batch ends there.
                Err(error) if rowsets.is_empty() => return (rowsets, Some(error)),
                Err(error) => {
                    row_error = Some(error);
                    break;
                }
            }
        }
        let ended = row_error.is_some();
        rowsets.push(MyRowset {
            affected,
            last_id,
            col_names,
            col_kinds,
            col_types,
            col_tables,
            col_flags,
            col_lengths,
            col_precisions,
            rows,
            row_error,
        });
        if ended {
            break;
        }
    }
    (rowsets, None)
}

/// Extracts a MySQL server error code from a driver error, or `1` for transport /
/// protocol errors that carry no SQL error number.
fn err_code(e: &mysql::Error) -> i64 {
    match e {
        mysql::Error::MySqlError(me) => me.code as i64,
        _ => 1,
    }
}

/// Extracts the 5-char SQLSTATE from a driver error. The `mysql` crate already
/// parses the ERR packet's SQLSTATE marker (the `#` byte followed by 5 chars)
/// into `MySqlError::state`, so no manual wire-protocol parsing is needed here.
/// Falls back to the generic `HY000` for transport/protocol errors that carry no
/// SQL error (not a `MySqlError`).
fn err_sqlstate(e: &mysql::Error) -> String {
    match e {
        mysql::Error::MySqlError(me) => me.state.clone(),
        _ => "HY000".to_string(),
    }
}

/// Parses a PDO `mysql:` DSN (semicolon-separated `key=value` pairs) into the
/// `mysql` client's connection options, plus a validated `charset` value (P2-3,
/// second tuple element) for the caller to apply. Recognises `host`, `port`,
/// `dbname`, `unix_socket`, the credential keys the prelude folds in (`user`,
/// `password`), `connect_timeout` (P2-1: seconds, mapped to `tcp_connect_timeout`
/// — backs `PDO::ATTR_TIMEOUT`, which the prelude folds into the DSN alongside
/// the credentials since the option needs to take effect before the socket
/// connects), and `charset`; other unknown keys are accepted and ignored.
/// Returns an error for a DSN without the `mysql:` prefix.
///
/// `charset` has no direct `OptsBuilder` knob in the `mysql` crate, so it is
/// returned as data rather than applied here — `MyConn::open` turns it into a
/// `SET NAMES <charset>` statement alongside `ATTR_INIT_COMMAND` (P1-9) via
/// `OptsBuilder::init`. It is validated here to only contain the identifier
/// characters a real MySQL charset name uses (`[A-Za-z0-9_]`), so a stray value
/// cannot inject SQL into that generated statement; an invalid value is silently
/// dropped (documented best-effort, matching the surrounding DSN parsing style).
///
/// The connect timeout is ALWAYS applied (F-CORE-10), defaulting to
/// [`DEFAULT_CONNECT_TIMEOUT_SECS`] (30 s) for php-src parity — pdo_mysql's
/// `mysql_options(MYSQL_OPT_CONNECT_TIMEOUT, …)` is unconditional, with
/// `PDO::ATTR_TIMEOUT` only *overriding* the 30 s value rather than lifting the
/// bound. A `connect_timeout=` DSN key (the seam the prelude folds `ATTR_TIMEOUT`
/// into) therefore wins over the default whenever it parses. Deliberate divergence
/// from php-src: the bound is only enforced on the TCP path, since the `mysql`
/// crate consults `tcp_connect_timeout` in `connect_tcp` alone and a `unix_socket`
/// DSN connects locally (where a black-holed peer — the hang this guards against —
/// cannot arise).
///
/// `found_rows` is the connection's `Pdo\Mysql::ATTR_FOUND_ROWS` constructor
/// option (F-MY-06), threaded in from the open entrypoint rather than read from
/// the DSN: it is an attribute, not a DSN key, and it has to be known *before*
/// the handshake because it only exists as a capability bit negotiated there.
pub fn build_opts(
    dsn: &str,
    found_rows: bool,
    ignore_space: bool,
) -> Result<(OptsBuilder, Option<String>), String> {
    let body = dsn
        .strip_prefix("mysql:")
        .ok_or_else(|| "could not find driver (expected a mysql: DSN)".to_string())?;
    let mut host: Option<String> = None;
    let mut port: Option<u16> = None;
    let mut dbname: Option<String> = None;
    let mut socket: Option<String> = None;
    let mut user: Option<String> = None;
    let mut password: Option<String> = None;
    let mut connect_timeout: Option<u64> = None;
    let mut charset: Option<String> = None;
    for pair in body.split(';') {
        let pair = pair.trim();
        if pair.is_empty() {
            continue;
        }
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        let value = value.trim().to_string();
        match key.trim() {
            "host" => host = Some(value),
            "port" => port = value.parse::<u16>().ok(),
            "dbname" => dbname = Some(value),
            "unix_socket" | "socket" => socket = Some(value),
            "user" => user = Some(percent_decode_credential(&value)),
            "password" => password = Some(percent_decode_credential(&value)),
            "connect_timeout" => connect_timeout = value.parse::<u64>().ok(),
            "charset" => {
                if !value.is_empty()
                    && value.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
                {
                    charset = Some(value);
                }
            }
            // any other key is accepted for DSN compatibility but has no direct
            // option here.
            _ => {}
        }
    }
    let mut opts = OptsBuilder::new().user(user).pass(password).db_name(dbname);
    // F-MY-02: `unix_socket` only wins when the DSN names no host, or names exactly
    // `localhost`. php-src's handle factory takes the socket under precisely that
    // condition — `if (vars[0].optval && !strcmp("localhost", vars[0].optval))`
    // (`mysql_driver.c:940-946`), with the DSN parser defaulting an absent `host` to
    // `"localhost"` — so `mysql:host=127.0.0.1;unix_socket=/tmp/mysql.sock` is
    // TCP-only in real PHP, the socket key silently ignored. Preferring the socket
    // whenever it was present (as this did) connected such a DSN to a DIFFERENT
    // server than php-src would. The comparison is case-sensitive, matching the
    // `strcmp`; `127.0.0.1` is deliberately NOT localhost here, exactly as in
    // php-src (and in the mysql client itself, where the two are distinct).
    // Otherwise connect over TCP, defaulting the host so a `mysql:dbname=…` DSN
    // still reaches a local server.
    let host_is_localhost = host.as_deref().is_none_or(|h| h == "localhost");
    match socket.filter(|_| host_is_localhost) {
        Some(sock) => opts = opts.socket(Some(sock)),
        None => {
            opts = opts.ip_or_hostname(Some(host.unwrap_or_else(|| "localhost".to_string())));
            if let Some(p) = port {
                opts = opts.tcp_port(p);
            }
        }
    }
    // F-MY-06: `Pdo\Mysql::ATTR_FOUND_ROWS` ORs `CLIENT_FOUND_ROWS` into the connect
    // capabilities (php-src `mysql_driver.c:776-778`), which switches what the server
    // reports as the affected-row count of an UPDATE — and so `PDOStatement::
    // rowCount()` — from "rows actually CHANGED" to "rows MATCHED by the WHERE
    // clause". Without it there was no way to opt into the matched-rows semantics
    // apps commonly rely on. The `mysql` crate ORs `additional_capabilities` into the
    // handshake's client flags (`conn/mod.rs:739`), and its forbidden-flag filter
    // covers only the capabilities the connection manages itself (`CLIENT_SSL`,
    // `CLIENT_COMPRESS`, `CLIENT_PROTOCOL_41`, the MULTI_* pair, …) — never
    // `CLIENT_FOUND_ROWS` — so the bit does reach the server.
    let mut capabilities = CapabilityFlags::empty();
    if found_rows {
        capabilities.insert(CapabilityFlags::CLIENT_FOUND_ROWS);
    }
    if ignore_space {
        capabilities.insert(CapabilityFlags::CLIENT_IGNORE_SPACE);
    }
    if !capabilities.is_empty() {
        opts = opts.additional_capabilities(capabilities);
    }
    // F-CORE-10: unconditional, so a DSN that names neither `connect_timeout` nor
    // (through the prelude) `ATTR_TIMEOUT` still inherits php-src's 30 s bound
    // instead of waiting out the OS TCP timeout. An explicit value — from either
    // seam, both of which land in `connect_timeout` above — wins over the default.
    let secs = connect_timeout.unwrap_or(DEFAULT_CONNECT_TIMEOUT_SECS);
    opts = opts.tcp_connect_timeout(Some(Duration::from_secs(secs)));
    Ok((opts, charset))
}

/// Parses the percent-escaped MySQL driver-option string emitted by the PDO
/// prelude. Unsupported security options fail the connection explicitly instead
/// of being accepted into an inert attribute bag.
fn parse_driver_options(config: &str) -> Result<MyDriverOptions, String> {
    let mut options = MyDriverOptions::default();
    for pair in config.split(';').filter(|pair| !pair.is_empty()) {
        let Some((key, raw_value)) = pair.split_once('=') else {
            continue;
        };
        let value = percent_decode_credential(raw_value);
        match key {
            "local" => options.local_infile = value == "1",
            "dir" if !value.is_empty() => {
                options.local_infile_directory = Some(PathBuf::from(value))
            }
            "compress" => options.compress = value == "1",
            "iotimeout" => {
                options.io_timeout_secs = value.parse::<u64>().ok().filter(|secs| *secs > 0)
            }
            "ignore" => options.ignore_space = value == "1",
            "multi" => options.multi_statements = value != "0",
            "servermulti" => options.handshake_multi_statements = value != "0",
            "mariadbext" => options.mariadb_extensions = value != "0",
            "stmtcache" => options.stmt_cache = value != "0",
            "lazysets" => options.lazy_rowsets = value != "0",
            "buffered" => options.buffered_query = value != "0",
            "capath" if !value.is_empty() => options.ssl_ca_path = Some(PathBuf::from(value)),
            "cipher" if !value.is_empty() => options.ssl_cipher = Some(value),
            "serverkey" if !value.is_empty() => {
                options.server_public_key = Some(PathBuf::from(value))
            }
            _ => {}
        }
    }
    if let Some(directory) = options.local_infile_directory.as_mut() {
        *directory = directory.canonicalize().map_err(|error| {
            format!(
                "Pdo\\Mysql::ATTR_LOCAL_INFILE_DIRECTORY '{}': {error}",
                directory.display()
            )
        })?;
        if !directory.is_dir() {
            return Err(format!(
                "Pdo\\Mysql::ATTR_LOCAL_INFILE_DIRECTORY '{}' is not a directory",
                directory.display()
            ));
        }
    }
    if let Some(public_key) = options.server_public_key.as_mut() {
        *public_key = public_key.canonicalize().map_err(|error| {
            format!(
                "Pdo\\Mysql::ATTR_SERVER_PUBLIC_KEY '{}': {error}",
                public_key.display()
            )
        })?;
        if !public_key.is_file() {
            return Err(format!(
                "Pdo\\Mysql::ATTR_SERVER_PUBLIC_KEY '{}' is not a file",
                public_key.display()
            ));
        }
    }
    Ok(options)
}

/// Builds the local-infile callback installed on every MySQL connection. Disabled
/// connections always reject the server request. Enabled connections read the
/// requested file bytes, optionally requiring the canonical path to remain below
/// `allowed_directory`, and never acknowledge an empty synthetic upload on error.
fn local_infile_handler(
    enabled: bool,
    allowed_directory: Option<PathBuf>,
) -> LocalInfileHandler {
    LocalInfileHandler::new(move |file_name, writer| {
        if !enabled {
            return Err(IoError::new(
                ErrorKind::PermissionDenied,
                "LOAD DATA LOCAL INFILE is disabled",
            ));
        }
        let requested = String::from_utf8_lossy(file_name);
        let path = PathBuf::from(requested.as_ref());
        let absolute = if path.is_absolute() {
            path
        } else {
            std::env::current_dir()?.join(path)
        };
        let canonical = absolute.canonicalize()?;
        if let Some(root) = &allowed_directory {
            if !canonical.starts_with(root) {
                return Err(IoError::new(
                    ErrorKind::PermissionDenied,
                    format!(
                        "LOCAL INFILE path '{}' is outside allowed directory '{}'",
                        canonical.display(),
                        root.display()
                    ),
                ));
            }
        }
        writer.write_all(&std::fs::read(canonical)?)
    })
}

/// Percent-decodes a `user=`/`password=` DSN value (F-CORE-02). The prelude
/// percent-encodes '%' and ';' on the credential it folds into the DSN — '%'
/// first, so the '%' introduced by encoding ';' as `%3B` is not itself
/// re-encoded — precisely so a ';' or '%' embedded in the username/password
/// survives `body.split(';')` above instead of truncating the credential.
/// This undoes that encoding; a value with no '%' is returned unchanged
/// (byte-identical) without allocating a new string. An invalid or truncated
/// escape (not two hex digits) is copied through verbatim rather than
/// rejected, since a bare '%' is legal in a value that predates this scheme.
fn percent_decode_credential(raw: &str) -> String {
    if !raw.contains('%') {
        return raw.to_string();
    }
    let b = raw.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            let hi = (b[i + 1] as char).to_digit(16).unwrap() as u8;
            let lo = (b[i + 2] as char).to_digit(16).unwrap() as u8;
            out.push((hi << 4) | lo);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Returns whether `b` is an identifier byte (`[A-Za-z0-9_]`), used to read a
/// `:name` placeholder's name.
fn is_ident_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Returns whether `bytes[i]` opens a MySQL comment and, if so, its exclusive end
/// index. The single definition of MySQL's three comment forms, shared by
/// `translate_placeholders` (which copies the region verbatim, never scanning it
/// for placeholders) and `sql_is_call_statement` (which skips it) so the two can
/// never drift apart:
/// - `--` line comment, but only when the second dash is followed by one of the
///   whitespace/control bytes `[ \t\v\f\r]` — the php-src `mysql_sql_parser.re`
///   COMMENTS rule. Without that trailing byte `a--b` is the arithmetic `a - -b`
///   (unlike PostgreSQL, where a bare `--` already comments);
/// - `#` line comment, with no trailing-whitespace requirement;
/// - `/* ... */` block comment, non-nested, running to EOF if unterminated.
///
/// A line comment ends *at* the newline (exclusive), which the caller then treats
/// as ordinary text/whitespace. An out-of-range `i` opens nothing (`None`), so a
/// caller scanning to EOF needs no separate bounds check.
fn scan_my_comment(bytes: &[u8], i: usize) -> Option<usize> {
    let len = bytes.len();
    match *bytes.get(i)? {
        b'-' if i + 2 < len
            && bytes[i + 1] == b'-'
            && matches!(bytes[i + 2], b' ' | b'\t' | b'\x0b' | b'\x0c' | b'\r') =>
        {
            let mut j = i + 2;
            while j < len && bytes[j] != b'\n' {
                j += 1;
            }
            Some(j)
        }
        b'#' => {
            let mut j = i + 1;
            while j < len && bytes[j] != b'\n' {
                j += 1;
            }
            Some(j)
        }
        // `/*! ... */` (optionally `/*!NNNNN ...`) is a MySQL version-gated
        // EXECUTABLE comment: the server strips the `/*!` marker and lexes the
        // body as ordinary SQL, so a `;` inside it separates statements and a
        // `?` inside it is a real placeholder. It must NOT be skipped as inert,
        // or `SELECT 1/*!;DROP t*/` slips a second statement past the
        // multi-statement guard. `/*!` is therefore not a comment here (the
        // caller re-lexes its body); a plain `/* ... */` still is.
        b'/' if i + 2 < len && bytes[i + 1] == b'*' && bytes[i + 2] == b'!' => None,
        // `/*M! ... */` (optionally `/*M!NNNNNN ...`) is MariaDB's executable
        // comment — same live-SQL semantics as `/*!`. The marker is
        // case-sensitive on the server (MariaDB 11.8: `/*M!` executes, `/*m!`
        // is inert), so only uppercase `M` is live here: matching `/*m!` too
        // would move `?` placeholders hidden in a genuinely inert comment.
        b'/' if i + 3 < len
            && bytes[i + 1] == b'*'
            && bytes[i + 2] == b'M'
            && bytes[i + 3] == b'!' =>
        {
            None
        }
        b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
            let mut j = i + 2;
            while j + 1 < len && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                j += 1;
            }
            Some(if j + 1 < len { j + 2 } else { len })
        }
        _ => None,
    }
}

/// Returns the end of a comment recognized by php-src's generic PDO scanner.
///
/// Unlike the MySQL-specific scanner, the generic scanner accepts every `--`
/// line comment and does not treat `#` as a comment opener. That distinction is
/// required for SQL Server temporary-table identifiers such as `#events`.
fn scan_pdo_comment(bytes: &[u8], i: usize) -> Option<usize> {
    let len = bytes.len();
    match *bytes.get(i)? {
        b'-' if i + 1 < len && bytes[i + 1] == b'-' => {
            let mut j = i + 2;
            while j < len && bytes[j] != b'\n' {
                j += 1;
            }
            Some(j)
        }
        b'/' if i + 1 < len && bytes[i + 1] == b'*' => {
            let mut j = i + 2;
            while j + 1 < len && !(bytes[j] == b'*' && bytes[j + 1] == b'/') {
                j += 1;
            }
            Some(if j + 1 < len { j + 2 } else { len })
        }
        _ => None,
    }
}

/// Returns whether `b` is whitespace to MySQL's lexer (`[ \t\n\v\f\r]`, the
/// `_MY_SPC` ctype class). Deliberately narrower than `str::trim_start`, which
/// also strips Unicode spaces (e.g. NBSP) that the server would reject as a
/// syntax error rather than skip.
fn is_my_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
}

/// Returns whether `sql` invokes a stored procedure (`CALL proc(...)`,
/// case-insensitive), ignoring any leading whitespace *and comments*. Used by
/// `prepare()` to set `MyStmt::is_call` — see `column_count`'s doc comment for why
/// a `CALL`'s prepare-time column count needs this special-casing. Requires a
/// non-identifier byte (or end of string) right after the keyword, so
/// `CALLBACK(...)` — a (nonsensical but not a stored-procedure-call) function-call
/// expression — is never mistaken for `CALL BACK(...)`.
///
/// The comment skipping is load-bearing, not cosmetic: the server ignores whatever
/// leads the statement, so `/* hint */ CALL p()` and `-- note\nCALL p()` are just as
/// much stored-procedure calls as a bare `CALL p()`. Testing only past the
/// whitespace left those mis-flagged as non-`CALL`, which handed the prelude the
/// genuine (but meaningless) prepare-time column count of `0` and so routed a
/// row-producing procedure into the no-result DML branch — silently discarding its
/// first row (the row-dropping bug `column_count` documents).
fn sql_is_call_statement(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    // Whitespace and the three comment forms can interleave in any order and
    // quantity ahead of the first keyword, so alternate between them until neither
    // consumes anything (a line comment stops at its newline, which the whitespace
    // pass then eats, so the loop always makes progress).
    loop {
        let start = i;
        while i < len && is_my_space(bytes[i]) {
            i += 1;
        }
        if let Some(end) = scan_my_comment(bytes, i) {
            i = end;
        }
        if i == start {
            break;
        }
    }
    let rest = &bytes[i..];
    if rest.len() < 4 || !rest[..4].eq_ignore_ascii_case(b"call") {
        return false;
    }
    rest.get(4).is_none_or(|&b| !is_ident_byte(b))
}

/// The client charsets mysqlnd's table (`mysqlnd_charset.c`) knows, each with the collation
/// number mysqlnd announces for it: its first entry of that name. Measured on php 8.5 against
/// MySQL 8.4 (every `SHOW CHARACTER SET` name through `set_charset()` then `change_user()`):
/// `utf8mb3` is unknown to mysqlnd (2019), and `utf8mb4` maps to 45 (`utf8mb4_general_ci`),
/// not the server's 255 default. The UCS-2/UTF-16/UTF-32 names are known to mysqlnd but the
/// server refuses them as a client charset (1231).
const MYSQLND_CHARSETS: &[(&str, u16)] = &[
    ("big5", 1), ("dec8", 3), ("cp850", 4), ("hp8", 6), ("koi8r", 7), ("latin1", 8),
    ("latin2", 9), ("swe7", 10), ("ascii", 11), ("ujis", 12), ("sjis", 13), ("hebrew", 16),
    ("tis620", 18), ("euckr", 19), ("koi8u", 22), ("gb2312", 24), ("greek", 25),
    ("cp1250", 26), ("gbk", 28), ("latin5", 30), ("armscii8", 32), ("utf8", 33),
    ("ucs2", 35), ("cp866", 36), ("keybcs2", 37), ("macce", 38), ("macroman", 39),
    ("cp852", 40), ("latin7", 41), ("utf8mb4", 45), ("cp1251", 51), ("utf16", 54),
    ("utf16le", 56), ("cp1256", 57), ("cp1257", 59), ("utf32", 60), ("binary", 63),
    ("geostd8", 92), ("cp932", 95), ("eucjpms", 97), ("gb18030", 248),
];

/// The canonical (lowercase) name of a charset mysqlnd knows, matched case-insensitively.
fn mysqlnd_charset_name(name: &str) -> Option<&'static str> {
    MYSQLND_CHARSETS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        .map(|(known, _)| *known)
}

/// The collation number mysqlnd announces for a charset it knows.
fn mysqlnd_charset_collation(name: &str) -> Option<u16> {
    MYSQLND_CHARSETS
        .iter()
        .find(|(known, _)| known.eq_ignore_ascii_case(name))
        .map(|(_, collation)| *collation)
}

/// Returns the exclusive end of a `--` line comment at `bytes[i]` under the server's lexer
/// rule, which is wider than php-src's client-side one in `scan_my_comment`: the second dash
/// may be followed by any whitespace or control byte (`my_isspace` / `my_iscntrl`, so LF,
/// 0x00-0x1f and 0x7f too) or by the end of the query. Only classifiers that predict what the
/// server runs use it; placeholder translation keeps php's rule.
fn scan_server_dash_comment(bytes: &[u8], i: usize) -> Option<usize> {
    if !bytes.get(i..)?.starts_with(b"--") {
        return None;
    }
    match bytes.get(i + 2) {
        None => Some(i + 2),
        Some(&b) if b <= b' ' || b == 0x7f => {
            let mut j = i + 2;
            while j < bytes.len() && bytes[j] != b'\n' {
                j += 1;
            }
            Some(j)
        }
        Some(_) => None,
    }
}

/// Whether a mysqli text statement can return several result sets while multi-statements are
/// off: a `CALL`, or an `EXECUTE` (of an SQL-level prepared `CALL`), behind any leading
/// whitespace and inert comments. A leading MySQL `/*!` / `/*!NNNNN` or MariaDB `/*M!`
/// executable comment answers `true` conservatively: whether its body runs depends on the
/// server version, and what follows it may be the statement. Such a statement streams so that
/// `query()` buffers only its first set (mysqlnd's `store_result()`); streaming a single-set
/// statement is still correct.
fn sql_may_return_several_sets(sql: &str) -> bool {
    let bytes = sql.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    loop {
        let start = i;
        while i < len && is_my_space(bytes[i]) {
            i += 1;
        }
        if let Some(end) = scan_my_comment(bytes, i) {
            i = end;
        } else if let Some(end) = scan_server_dash_comment(bytes, i) {
            i = end;
        }
        if bytes[i..].starts_with(b"/*!") || bytes[i..].starts_with(b"/*M!") {
            return true;
        }
        if i == start {
            break;
        }
    }
    let rest = &bytes[i..];
    [&b"call"[..], &b"execute"[..]].iter().any(|keyword| {
        rest.len() >= keyword.len()
            && rest[..keyword.len()].eq_ignore_ascii_case(keyword)
            && rest.get(keyword.len()).is_none_or(|&b| !is_ident_byte(b))
    })
}

/// Returns whether `sql` contains a second non-empty statement after a real
/// semicolon separator. Quoted regions and MySQL comments are skipped with the
/// same escape rules as placeholder translation, so a semicolon inside data
/// never trips `ATTR_MULTI_STATEMENTS = false`.
pub(crate) fn sql_has_multiple_statements(
    bytes: &[u8],
    no_backslash_escapes: bool,
    charset: &str,
) -> bool {
    // Operates on RAW bytes, never a lossy-UTF-8 String: a GBK/sjis query is not
    // valid UTF-8, and `from_utf8_lossy` would replace the lead byte with U+FFFD
    // before the scan, defeating the charset-aware lexing below.
    // The scanner must lex string literals and identifiers the way the SERVER
    // will: under a GBK-family charset, `<lead><0x5C>` is one character, so a
    // charset-blind scanner treats that `0x5C` as a backslash escape, skips the
    // real closing quote, and never sees the `;` that follows — admitting a
    // second statement. Consult the same per-charset table the escape uses.
    let mb = mb_charset(charset);
    let mut i = 0usize;
    let mut saw_statement = false;
    let mut completed_statement = false;
    while i < bytes.len() {
        if is_my_space(bytes[i]) {
            i += 1;
            continue;
        }
        if let Some(end) = scan_my_comment(bytes, i) {
            i = end;
            continue;
        }
        if bytes[i] == b';' {
            if saw_statement {
                completed_statement = true;
                saw_statement = false;
            }
            i += 1;
            continue;
        }
        if completed_statement {
            return true;
        }
        saw_statement = true;
        if matches!(bytes[i], b'\'' | b'"') {
            i = scan_my_string(bytes, i, bytes[i], no_backslash_escapes, mb)
                .unwrap_or(bytes.len());
            continue;
        }
        if bytes[i] == b'`' {
            i += 1;
            while i < bytes.len() {
                // A multibyte character inside the identifier is opaque, so a
                // trailing `` ` `` byte cannot falsely close it.
                if let Some(mb) = &mb {
                    let n = mb.complete_char_len(bytes, i);
                    if n >= 2 {
                        i += n;
                        continue;
                    }
                }
                if bytes[i] == b'`' {
                    if i + 1 < bytes.len() && bytes[i + 1] == b'`' {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    false
}

/// The multibyte structure of a charset whose valid characters can end in a
/// byte that would otherwise be an escape (`0x5C` `\` or `0x27` `'`), so naive
/// byte substitution is injectable. `None` for an ASCII-compatible charset
/// (utf8, latin1, ascii, …) where byte substitution is safe. The per-charset
/// lead/trail bands are MySQL's own (verified byte-for-byte against php's
/// `mysql_real_escape_string`): getting them right is load-bearing, because a
/// single band that assumed `0x5C` was a valid trail for every charset would
/// re-open the breakout on sjis/cp932/euckr/ujis (where `0xBF` is not a lead,
/// or `0x5C` is not a valid trail).
#[derive(Clone, Copy)]
struct MbCharset {
    /// Whether `b` can begin a multibyte character (a byte in this set that does
    /// NOT complete a character is a dangling lead — escaped, matching php).
    is_lead: fn(u8) -> bool,
    /// The length of the COMPLETE multibyte character starting at `bytes[i]`
    /// (`bytes[i]` is known to be a lead), or `0` when the bytes there do not
    /// form a complete character. This is the `ismbchar` predicate MySQL uses,
    /// and it is per-charset because a single lead/trail band gets `big5`
    /// (lead `0xA1..=0xF9`, not `0x81`), `euckr` (UHC trails), and `ujis`
    /// (`0x8E` two-byte with a `0xA1..=0xDF` trail, `0x8F` THREE-byte) wrong —
    /// wrong in the unsafe direction, re-opening the trailing-byte breakout.
    char_len: fn(&[u8], usize) -> usize,
}

impl MbCharset {
    /// Length of a complete multibyte character at `bytes[i]`, or 0.
    fn complete_char_len(&self, bytes: &[u8], i: usize) -> usize {
        if (self.is_lead)(bytes[i]) {
            (self.char_len)(bytes, i)
        } else {
            0
        }
    }
}

/// Classifies `charset` for escaping, keyed on the leading name token so `gbk`,
/// `gbk_chinese_ci`, `gb2312`, `gb18030`, `big5`, `sjis`, `cp932`, `euckr`,
/// `ujis`/`eucjpms` all match case-insensitively. Any other name (utf8*,
/// latin*, ascii, binary, …) is ASCII-safe → `None`. The lead sets and
/// `char_len` predicates are MySQL's own, verified byte-for-byte against php's
/// `mysql_real_escape_string` over a 221-input × 9-charset differential.
fn mb_charset(charset: &str) -> Option<MbCharset> {
    let name = charset.trim().to_ascii_lowercase();
    let head: &str = name.split(|c| c == '_' || c == '-').next().unwrap_or(&name);
    // -- lead predicates --
    /// Reports whether a byte can begin a GBK multibyte character.
    fn gbk_lead(b: u8) -> bool { (0x81..=0xFE).contains(&b) }
    /// Reports whether a byte can begin a BIG5 multibyte character.
    fn big5_lead(b: u8) -> bool { (0xA1..=0xF9).contains(&b) }
    /// Reports whether a byte can begin a Shift-JIS multibyte character.
    fn sjis_lead(b: u8) -> bool { (0x81..=0x9F).contains(&b) || (0xE0..=0xFC).contains(&b) }
    /// Reports whether a byte can begin a GB2312 multibyte character.
    fn gb2312_lead(b: u8) -> bool { (0xA1..=0xF7).contains(&b) }
    /// Reports whether a byte can begin a EUC-KR multibyte character.
    fn euckr_lead(b: u8) -> bool { (0xA1..=0xFE).contains(&b) }
    /// Reports whether a byte can begin a EUC-JP multibyte character.
    fn eucjp_lead(b: u8) -> bool { (0xA1..=0xFE).contains(&b) || b == 0x8E || b == 0x8F }
    // -- char_len predicates (bytes[i] is already a lead) --
    /// Returns a valid GBK character length at the supplied offset, or zero for invalid bytes.
    fn gbk_len(b: &[u8], i: usize) -> usize {
        let t = *b.get(i + 1).unwrap_or(&0);
        if (0x40..=0x7E).contains(&t) || (0x80..=0xFE).contains(&t) { 2 } else { 0 }
    }
    /// Returns a valid BIG5 character length at the supplied offset, or zero for invalid bytes.
    fn big5_len(b: &[u8], i: usize) -> usize {
        let t = *b.get(i + 1).unwrap_or(&0);
        if (0x40..=0x7E).contains(&t) || (0xA1..=0xFE).contains(&t) { 2 } else { 0 }
    }
    /// Returns a valid Shift-JIS character length at the supplied offset, or zero for invalid bytes.
    fn sjis_len(b: &[u8], i: usize) -> usize {
        let t = *b.get(i + 1).unwrap_or(&0);
        if (0x40..=0x7E).contains(&t) || (0x80..=0xFC).contains(&t) { 2 } else { 0 }
    }
    /// Returns a valid GB2312 character length at the supplied offset, or zero for invalid bytes.
    fn gb2312_len(b: &[u8], i: usize) -> usize {
        let t = *b.get(i + 1).unwrap_or(&0);
        if (0xA1..=0xFE).contains(&t) { 2 } else { 0 }
    }
    /// Returns a valid EUC-KR character length at the supplied offset, or zero for invalid bytes.
    fn euckr_len(b: &[u8], i: usize) -> usize {
        // MySQL `euckr` is EUC-KR (KS X 1001), trail 0xA1..=0xFE (never 0x5C) —
        // NOT UHC/cp949, whose wider ASCII-range trails php does not honor here.
        let t = *b.get(i + 1).unwrap_or(&0);
        if (0xA1..=0xFE).contains(&t) { 2 } else { 0 }
    }
    /// Returns a valid EUC-JP character length at the supplied offset, or zero for invalid bytes.
    fn eucjp_len(b: &[u8], i: usize) -> usize {
        match b[i] {
            // Half-width katakana: 0x8E + one 0xA1..=0xDF byte.
            0x8E => {
                let t = *b.get(i + 1).unwrap_or(&0);
                if (0xA1..=0xDF).contains(&t) { 2 } else { 0 }
            }
            // JIS X 0212: 0x8F + two 0xA1..=0xFE bytes (three bytes total).
            0x8F => {
                let t1 = *b.get(i + 1).unwrap_or(&0);
                let t2 = *b.get(i + 2).unwrap_or(&0);
                if (0xA1..=0xFE).contains(&t1) && (0xA1..=0xFE).contains(&t2) { 3 } else { 0 }
            }
            // JIS X 0208: two 0xA1..=0xFE bytes.
            _ => {
                let t = *b.get(i + 1).unwrap_or(&0);
                if (0xA1..=0xFE).contains(&t) { 2 } else { 0 }
            }
        }
    }
    match head {
        // gb18030 is treated as its two-byte subset; a real four-byte sequence
        // has a 0x30..=0x39 second byte (never 0x5C/0x27), so gbk_len returns 0
        // there and the lead is escaped — over-escaping, which is safe.
        "gbk" | "gb18030" => Some(MbCharset { is_lead: gbk_lead, char_len: gbk_len }),
        "big5" => Some(MbCharset { is_lead: big5_lead, char_len: big5_len }),
        "sjis" | "cp932" => Some(MbCharset { is_lead: sjis_lead, char_len: sjis_len }),
        "gb2312" => Some(MbCharset { is_lead: gb2312_lead, char_len: gb2312_len }),
        "euckr" => Some(MbCharset { is_lead: euckr_lead, char_len: euckr_len }),
        "ujis" | "eucjpms" => Some(MbCharset { is_lead: eucjp_lead, char_len: eucjp_len }),
        _ => None,
    }
}

/// Escapes `data` for embedding inside a `'…'` MySQL string literal, mirroring
/// `mysql_real_escape_string` byte-for-byte.
///
/// - Under `NO_BACKSLASH_ESCAPES`, only `'` is doubled (backslash is a literal
///   there, so backslash-escaping would be unsafe — mysqlnd does the same).
/// - Otherwise NUL, `\n`, `\r`, `\`, `'`, `"`, and Ctrl-Z are backslash-escaped.
/// - For a multibyte charset, a byte that begins a COMPLETE valid two-byte
///   character (per that charset's real lead/trail bands) is copied with its
///   trailing byte verbatim, so an embedded `\`/`'` trailing byte is consumed as
///   part of the character. A byte that is a lead in the charset but does not
///   complete a character is itself backslash-escaped, so it cannot later absorb
///   the backslash of an escaped quote (the breakout). A byte that is not a lead
///   in the charset (e.g. `0xBF` under sjis) falls through to the ordinary
///   escape switch — copied raw unless it is a special.
///
/// Verified byte-for-byte against php's `mysql_real_escape_string` over a
/// 221-input × 9-charset differential: ZERO under-escapes (breakouts) on any
/// charset, byte-identical for gbk/big5/sjis/cp932/gb2312/ujis/utf8mb4/latin1.
/// The only divergences are SAFE over-escapes: a lead byte at the very END of
/// the value (php copies it raw — harmless, the closing `'` can never form a
/// character with it) and gb18030 four-byte sequences (their `0x30..=0x39`
/// second byte is not a valid two-byte trail, so the lead is escaped).
pub(crate) fn my_real_escape(data: &[u8], charset: &str, no_backslash_escapes: bool) -> Vec<u8> {
    if no_backslash_escapes {
        let mut out = Vec::with_capacity(data.len());
        for &b in data {
            if b == b'\'' {
                out.push(b'\'');
            }
            out.push(b);
        }
        return out;
    }
    let mb = mb_charset(charset);
    let mut out = Vec::with_capacity(data.len() + 8);
    let mut i = 0;
    while i < data.len() {
        let b = data[i];
        if let Some(mb) = &mb {
            if (mb.is_lead)(b) {
                let n = mb.complete_char_len(data, i);
                if n >= 2 {
                    // Complete multibyte character: copy all its bytes opaquely,
                    // so an embedded `\`/`'` trailing byte is part of the char.
                    out.extend_from_slice(&data[i..i + n]);
                    i += n;
                    continue;
                }
                // A lead byte that does not complete a character is escaped, so
                // it cannot swallow the backslash of a following escaped quote
                // (the breakout). This over-escapes a lead at the very end of the
                // value (php would copy it raw, since the caller's closing `'` can
                // never form a character with it), but over-escaping is always
                // SAFE and the extra `\` before a lone lead byte is harmless.
                out.push(b'\\');
                out.push(b);
                i += 1;
                continue;
            }
        }
        match b {
            0 => out.extend_from_slice(b"\\0"),
            b'\n' => out.extend_from_slice(b"\\n"),
            b'\r' => out.extend_from_slice(b"\\r"),
            b'\\' => out.extend_from_slice(b"\\\\"),
            b'\'' => out.extend_from_slice(b"\\'"),
            b'"' => out.extend_from_slice(b"\\\""),
            0x1A => out.extend_from_slice(b"\\Z"),
            _ => out.push(b),
        }
        i += 1;
    }
    out
}

/// Returns the new **client** charset a `SET` statement selects, so the
/// connection can track its live charset for charset-aware escaping without a
/// round-trip. `None` for any statement that does not change it.
///
/// Recognizes both the high-level forms — `SET NAMES <cs>`,
/// `SET CHARACTER SET <cs>`, `SET CHARSET <cs>` — and a direct assignment to
/// the session variable that actually governs how the server lexes the string
/// literals we escape: `SET [SESSION|LOCAL] [@@[SESSION.|LOCAL.]]
/// character_set_client = <value>` (value bare or quoted). `character_set_client`
/// is the ONLY one that matters for escaping (it decides where a string literal
/// ends); `character_set_connection`/`_results` do not change literal parsing,
/// and `GLOBAL`/`@@GLOBAL.` does not affect the current session — both are
/// deliberately ignored. Without this, a `SET character_set_client = gbk` would
/// leave the escape on a stale utf8mb4 table while the server reads gbk, which
/// is the trailing-byte breakout through a different door.
fn charset_after_set_names(sql: &str) -> Option<String> {
    let trimmed = sql.trim_start();
    let up = trimmed.to_ascii_uppercase();
    // Byte offset back into the original (mixed-case) string for a suffix of the
    // uppercased string (ASCII uppercasing preserves byte length).
    let orig = |suffix: &str| &trimmed[trimmed.len() - suffix.len()..];
    for kw in ["SET NAMES ", "SET CHARACTER SET ", "SET CHARSET "] {
        if let Some(r) = up.strip_prefix(kw) {
            return charset_ident(orig(r));
        }
    }
    // SET [SESSION|LOCAL] [@@[SESSION.|LOCAL.]]character_set_client = <value>
    let after_set = up.strip_prefix("SET ")?;
    let after_scope = after_set
        .strip_prefix("SESSION ")
        .or_else(|| after_set.strip_prefix("LOCAL "))
        .unwrap_or(after_set)
        .trim_start();
    let after_at = after_scope
        .strip_prefix("@@SESSION.")
        .or_else(|| after_scope.strip_prefix("@@LOCAL."))
        .or_else(|| after_scope.strip_prefix("@@"))
        .unwrap_or(after_scope);
    let after_var = after_at.strip_prefix("CHARACTER_SET_CLIENT")?;
    let after_eq = after_var.trim_start().strip_prefix('=')?;
    charset_ident(orig(after_eq))
}

/// Extracts a charset identifier from a value that may be bare (`gbk`) or quoted
/// (`'gbk'` / `"gbk"` / `` `gbk` ``), lowercased. `None` when no identifier
/// begins the value.
fn charset_ident(value: &str) -> Option<String> {
    let value = value.trim_start();
    let value = value
        .strip_prefix('\'')
        .or_else(|| value.strip_prefix('"'))
        .or_else(|| value.strip_prefix('`'))
        .unwrap_or(value);
    let token: String = value
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    if token.is_empty() {
        None
    } else {
        Some(token.to_ascii_lowercase())
    }
}

/// Scans a MySQL quoted region opened by `quote` (`'` or `"`) starting at
/// `start` (the index of the opening quote byte), returning the exclusive end
/// index just past the closing quote, or `None` when it is unterminated. Both quote
/// styles are string literals in MySQL's default `sql_mode` and share the same
/// escaping: a doubled quote (`''`/`""`) is a literal quote, and a backslash
/// escapes the following byte unconditionally (so `\'`/`\"`/`\\` never
/// terminate or mis-parse the string).
///
/// F-MY-03: under the `NO_BACKSLASH_ESCAPES` `sql_mode` (`no_backslash_escapes`
/// true) the SERVER treats `\` as an ordinary byte inside a string literal —
/// doubling is then the ONLY escape. This is the same server-side fact
/// `PDO::quote()`'s MySQL branch already keys off (it falls back to `''`-doubling
/// there), and the scanner has to agree with it: assuming backslash-escaping in
/// that mode makes the scanner disagree with the server about where a literal
/// ENDS, so a `?`/`:name` the server sees as a real placeholder can be swallowed
/// as string content (e.g. `'a\' , ?` — the server closes the literal at the `'`
/// after the backslash, this scanner would not), yielding a bound-parameter count
/// that disagrees with the server's real placeholder count.
fn scan_my_string(
    bytes: &[u8],
    start: usize,
    quote: u8,
    no_backslash_escapes: bool,
    mb: Option<MbCharset>,
) -> Option<usize> {
    let len = bytes.len();
    let mut j = start + 1;
    loop {
        if j >= len {
            return None;
        }
        // A complete multibyte character is opaque and must be consumed BEFORE
        // the escape/quote checks: under a GBK-family charset `<lead><0x5C>` is
        // one character, so its `0x5C` is a trail byte, not a backslash escape,
        // and `<lead><0x60>`… never matters here since `0x27`/`0x22` are below
        // every charset's trail range and so are never swallowed as a trail —
        // the real closing quote is always seen.
        if let Some(mb) = &mb {
            let n = mb.complete_char_len(bytes, j);
            if n >= 2 {
                j += n;
                continue;
            }
        }
        let cj = bytes[j];
        if !no_backslash_escapes && cj == b'\\' && j + 1 < len {
            j += 2;
            continue;
        }
        if cj == quote {
            if j + 1 < len && bytes[j + 1] == quote {
                j += 2;
                continue;
            }
            return Some(j + 1);
        }
        j += 1;
    }
}

/// Translates PDO `?` and `:name` placeholders to MySQL's positional `?`,
/// returning the rewritten SQL, the bare-name → 1-based-slot map, a per-`?`
/// `order` (the slot each emitted `?` reads), and whether the SQL mixed a
/// positional `?` with a named `:name` (PDO forbids this combination;
/// `prepare()` checks the flag and raises `HY093` before ever reaching the
/// server).
///
/// The scanner tracks these mutually exclusive regions, copying each verbatim
/// (never scanning `?`/`:name` inside them) before resuming normal placeholder
/// scanning:
/// - `-- ...` and `# ...` line comments (to end of line or EOF);
/// - `/* ... */` block comments (non-nested, to the first `*/` or EOF);
/// - `'...'` and `"..."` string literals — both quote styles honor the doubled-
///   quote escape (`''`/`""`) and, unless `no_backslash_escapes` is set, backslash
///   escapes (`\'`, `\"`, `\\`, …), per MySQL's default `sql_mode`;
/// - `` `...` `` backtick-quoted identifiers, with `` `` `` as the doubled-quote
///   escape (no backslash escaping here).
///
/// `no_backslash_escapes` is the connection's LIVE `NO_BACKSLASH_ESCAPES`
/// `sql_mode` state (F-MY-03), threaded in from `MyConn::prepare` — see
/// [`scan_my_string`] for why a scanner that disagrees with the server about
/// backslash escaping also disagrees with it about the placeholder count. It only
/// affects the two string-literal forms: a backtick-quoted identifier never
/// honors backslash escapes in either mode, and a comment has no escapes at all.
///
/// A run of two or more `?` (e.g. `??`) is a single verbatim text token (php-src
/// treats it the same way) and allocates no slot; only a lone `?` is a real
/// positional placeholder. Symmetrically, a run of two or more `:` is left
/// untouched rather than read as a named placeholder.
///
/// A `:name` immediately preceded by an alphanumeric byte is NOT a named
/// placeholder (matching php-src's `pdo_sql_parser.re`, which skips the same
/// way).
#[cfg(any(test, feature = "cubrid", feature = "oci"))]
pub fn translate_placeholders(
    sql: &str,
    no_backslash_escapes: bool,
) -> (String, HashMap<String, i64>, Vec<i64>, bool) {
    translate_placeholders_str(sql, no_backslash_escapes, true)
}

/// `&str` front of [`translate_placeholders_bytes`] for drivers whose statements are
/// text; valid UTF-8 in gives valid UTF-8 out because only ASCII bytes are inserted.
#[cfg(any(
    test,
    feature = "cubrid",
    feature = "oci",
    feature = "dblib",
    feature = "firebird",
    feature = "odbc",
    feature = "informix",
    feature = "ibm",
    feature = "sqlsrv"
))]
fn translate_placeholders_str(
    sql: &str,
    no_backslash_escapes: bool,
    mysql_rules: bool,
) -> (String, HashMap<String, i64>, Vec<i64>, bool) {
    let (out, named, order, mixed) =
        translate_placeholders_bytes(sql.as_bytes(), no_backslash_escapes, mysql_rules);
    (
        String::from_utf8(out).expect("valid UTF-8 in, valid UTF-8 out"),
        named,
        order,
        mixed,
    )
}

/// Translates placeholders with php-src's generic PDO scanner rules.
///
/// PDO_DBLIB, PDO_FIREBIRD, PDO_ODBC, PDO_INFORMIX, PDO_IBM, and PDO_SQLSRV use
/// the shared scanner, where `#` is ordinary SQL text and backslashes do not
/// escape quote delimiters.
#[cfg(any(
    test,
    feature = "dblib",
    feature = "firebird",
    feature = "odbc",
    feature = "informix",
    feature = "ibm",
    feature = "sqlsrv"
))]
/// Translates generic PDO named placeholders to positional slots without MySQL-specific quoting rules.
pub(crate) fn translate_pdo_placeholders(
    sql: &str,
) -> (String, HashMap<String, i64>, Vec<i64>, bool) {
    translate_placeholders_str(sql, true, false)
}

/// Implements placeholder translation for either the MySQL or generic PDO dialect,
/// on bytes: a statement holding bytes that are not valid UTF-8 (a literal in a gbk,
/// sjis or latin1 connection) is translated without being refused or re-encoded.
pub(crate) fn translate_placeholders_bytes(
    sql: &[u8],
    no_backslash_escapes: bool,
    mysql_rules: bool,
) -> (Vec<u8>, HashMap<String, i64>, Vec<i64>, bool) {
    let bytes = sql;
    let len = bytes.len();
    let mut out: Vec<u8> = Vec::with_capacity(sql.len() + 8);
    let mut named: HashMap<String, i64> = HashMap::new();
    let mut order: Vec<i64> = Vec::new();
    let mut next_slot: i64 = 1;
    let mut i = 0;
    let mut saw_positional = false;
    let mut saw_named = false;
    while i < len {
        let c = bytes[i];
        // Copy the active dialect's comments verbatim so markers inside them are
        // never mistaken for placeholders.
        let comment_end = if mysql_rules {
            scan_my_comment(bytes, i)
        } else {
            scan_pdo_comment(bytes, i)
        };
        if let Some(end) = comment_end {
            if c == b'/'
                && i + 1 < len
                && bytes[i + 1] == b'*'
                && end == len
                && (len < 2 || &bytes[len - 2..] != b"*/")
            {
                // php-src's re2c scanner backtracks an unterminated block comment
                // to its one-byte fallback instead of swallowing the rest of the
                // statement. Copy only '/' so '*' and later placeholders are scanned.
                out.push(b'/');
                i += 1;
                continue;
            }
            out.extend_from_slice(&bytes[i..end]);
            i = end;
            continue;
        }
        match c {
            b'\'' | b'"' => {
                if let Some(end) =
                    scan_my_string(bytes, i, c, no_backslash_escapes || !mysql_rules, None)
                {
                    out.extend_from_slice(&bytes[i..end]);
                    i = end;
                } else {
                    // Match php-src's scanner fallback for an unterminated quote:
                    // the opener is ordinary text and following placeholders remain visible.
                    out.push(c);
                    i += 1;
                }
            }
            b'`' if mysql_rules => {
                // Backtick-quoted identifier: verbatim, with doubled `` `` ``
                // as the escape (no backslash escaping here).
                let start = i;
                let mut j = i + 1;
                loop {
                    if j >= len {
                        break;
                    }
                    if bytes[j] == b'`' {
                        if j + 1 < len && bytes[j + 1] == b'`' {
                            j += 2;
                            continue;
                        }
                        j += 1;
                        break;
                    }
                    j += 1;
                }
                out.extend_from_slice(&bytes[start..j]);
                i = j;
            }
            b'?' => {
                // A run of 2+ `?` is a single verbatim text token, no slot
                // allocated; a lone `?` is a fresh positional placeholder.
                let mut j = i + 1;
                while j < len && bytes[j] == b'?' {
                    j += 1;
                }
                if j - i >= 2 {
                    out.extend_from_slice(&bytes[i..j]);
                    i = j;
                } else {
                    out.push(b'?');
                    order.push(next_slot);
                    next_slot += 1;
                    saw_positional = true;
                    i += 1;
                }
            }
            b':' => {
                // A run of 2+ `:` is a single verbatim text token, never a named
                // placeholder — php-src's `MULTICHAR = [:]{2,}` rule is greedy
                // (re2c's maximal munch swallows the whole contiguous run). The run
                // must be consumed WHOLE: taking colons two at a time leaves the
                // third one of an odd run (`:::c`) to be re-scanned as a fresh
                // `:c`, conjuring a named placeholder php-src never emits. Mirrors
                // the `?`-run handling above.
                let mut run_end = i + 1;
                while run_end < len && bytes[run_end] == b':' {
                    run_end += 1;
                }
                if run_end - i >= 2 {
                    out.extend_from_slice(&bytes[i..run_end]);
                    i = run_end;
                    continue;
                }
                let start = i + 1;
                let mut j = start;
                while j < len && is_ident_byte(bytes[j]) {
                    j += 1;
                }
                if j == start {
                    // A bare colon (not a named placeholder); emit verbatim.
                    out.push(b':');
                    i += 1;
                    continue;
                }
                // php-src's `pdo_sql_parser.re` only treats `:name` as a bind
                // placeholder when the byte immediately before the colon is
                // NOT alphanumeric (BUG 2). Emit the colon verbatim; the
                // identifier bytes are then re-scanned as ordinary text by
                // the default arm on the next iterations.
                if i > 0 && bytes[i - 1].is_ascii_alphanumeric() {
                    out.push(b':');
                    i += 1;
                    continue;
                }
                // Identifier runs are `[A-Za-z0-9_]`, so always valid UTF-8.
                let name = String::from_utf8_lossy(&bytes[start..j]).into_owned();
                // Reused names share a slot; first sight allocates the next slot.
                let slot = *named.entry(name).or_insert_with(|| {
                    let s = next_slot;
                    next_slot += 1;
                    s
                });
                out.push(b'?');
                order.push(slot);
                saw_named = true;
                i = j;
            }
            _ => {
                // Every other byte is copied unchanged, whatever the connection
                // charset makes of it (UTF-8 sequences, gbk/sjis trail bytes,
                // invalid sequences): no byte is ever re-encoded.
                out.push(c);
                i += 1;
            }
        }
    }
    let mixed = saw_positional && saw_named;
    (out, named, order, mixed)
}

/// Renders one bound value as a SQL literal for an emulated prepare. A string
/// goes through [`my_real_escape`] with the connection's charset and
/// `NO_BACKSLASH_ESCAPES` status (php quotes each bound string through
/// `mysql_real_escape_string_quote` the same way), so a multibyte charset
/// (gbk, big5, sjis) cannot swallow the backslash of an escaped quote. Scalars
/// keep mysql_common's rendering. A text bind (`text`) always keeps its exact bytes
/// in the quoted literal, even when they are not valid UTF-8 (php sends them
/// raw); binary bytes that are not valid UTF-8 become a `0x…` hex literal, which
/// holds no quote or backslash at all.
///
/// `national` is the `PDO::PARAM_STR_NATL` flag. php emits `N'<escaped bytes>'`: a
/// utf8mb3 string whose source bytes the server reads in the connection charset.
/// The quoted form keeps that `N` prefix. The hex fallback cannot take a prefix
/// (`N0x..` is invalid SQL), so it is spelled
/// `CONVERT(_<charset> 0x.. USING utf8mb3)`, the same bytes read in the same charset
/// and converted to the national charset, with no quote or backslash in it. A
/// charset name that is not a plain identifier gets the unprefixed hex literal.
fn render_emulated_value(
    value: &Value,
    charset: &str,
    no_backslash_escape: bool,
    national: bool,
    text: bool,
) -> Vec<u8> {
    if let Value::Bytes(bytes) = value {
        // A text bind keeps its exact bytes whatever the connection charset (php
        // quotes the raw bytes through `mysql_real_escape_string_quote`), so a gbk
        // or sjis literal that is not valid UTF-8 still goes out as a quoted
        // literal. Binary (`PARAM_LOB`) bytes that are not valid UTF-8 keep the
        // hex literal, which is valid in any charset.
        if text || std::str::from_utf8(bytes).is_ok() {
            let escaped = my_real_escape(bytes, charset, no_backslash_escape);
            // The escape only inserts ASCII bytes, but a lead byte it escapes can split a
            // multi-byte UTF-8 character; for non-text values that case falls through to
            // the hex literal.
            if text || std::str::from_utf8(&escaped).is_ok() {
                let mut literal = Vec::with_capacity(escaped.len() + 3);
                if national {
                    literal.push(b'N');
                }
                literal.push(b'\'');
                literal.extend_from_slice(&escaped);
                literal.push(b'\'');
                return literal;
            }
        }
        if bytes.is_empty() {
            return if national { b"N''".to_vec() } else { b"''".to_vec() };
        }
        let mut hex = String::with_capacity(bytes.len() * 2 + 2);
        hex.push_str("0x");
        for byte in bytes {
            hex.push_str(&format!("{byte:02X}"));
        }
        let plain_charset = !charset.is_empty()
            && charset.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if national && plain_charset {
            return format!("CONVERT(_{charset} {hex} USING utf8mb3)").into_bytes();
        }
        return hex.into_bytes();
    }
    // Scalars and NULL are not strings: a national prefix would make `N42` / `NNULL`.
    value.as_sql(no_backslash_escape).into_bytes()
}

/// Replaces the translated statement's real `?` markers with safely quoted
/// MySQL literals while preserving markers inside comments and quoted regions.
/// `charset` is the connection's live charset, used to escape bound strings.
///
/// Works on bytes end to end (`text[i]` marks a text bind whose exact bytes must
/// reach the server even when they are not valid UTF-8), so a gbk/sjis/latin1
/// statement or bind is never refused or re-encoded.
fn interpolate_emulated_bytes(
    sql: &[u8],
    values: &[Value],
    national: &[bool],
    text: &[bool],
    no_backslash_escape: bool,
    charset: &str,
) -> Result<Vec<u8>, String> {
    let bytes = sql;
    let mut out: Vec<u8> = Vec::with_capacity(sql.len() + values.len() * 8);
    let mut value_index = 0usize;
    let mut i = 0usize;
    while i < bytes.len() {
        if let Some(end) = scan_my_comment(bytes, i) {
            if bytes[i] == b'/'
                && i + 1 < bytes.len()
                && bytes[i + 1] == b'*'
                && end == bytes.len()
                && (bytes.len() < 2 || &bytes[bytes.len() - 2..] != b"*/")
            {
                out.push(b'/');
                i += 1;
                continue;
            }
            out.extend_from_slice(&bytes[i..end]);
            i = end;
            continue;
        }
        match bytes[i] {
            quote @ (b'\'' | b'"') => {
                if let Some(end) = scan_my_string(bytes, i, quote, no_backslash_escape, None) {
                    out.extend_from_slice(&bytes[i..end]);
                    i = end;
                } else {
                    out.push(quote);
                    i += 1;
                }
            }
            b'`' => {
                let start = i;
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'`' {
                        i += 1;
                        if i < bytes.len() && bytes[i] == b'`' {
                            i += 1;
                            continue;
                        }
                        break;
                    }
                    i += 1;
                }
                out.extend_from_slice(&bytes[start..i]);
            }
            b'?' => {
                let mut end = i + 1;
                while end < bytes.len() && bytes[end] == b'?' {
                    end += 1;
                }
                if end - i > 1 {
                    out.extend_from_slice(&bytes[i..end]);
                    i = end;
                    continue;
                }
                let value = values.get(value_index).ok_or_else(|| {
                    "Invalid parameter number: number of bound variables does not match number of tokens"
                        .to_string()
                })?;
                let is_national = national.get(value_index).copied().unwrap_or(false);
                let is_text = text.get(value_index).copied().unwrap_or(false);
                out.extend_from_slice(&render_emulated_value(
                    value,
                    charset,
                    no_backslash_escape,
                    is_national,
                    is_text,
                ));
                value_index += 1;
                i += 1;
            }
            _ => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    if value_index != values.len() {
        return Err(
            "Invalid parameter number: number of bound variables does not match number of tokens"
                .to_string(),
        );
    }
    Ok(out)
}

/// `&str` front of [`interpolate_emulated_bytes`] with every bind treated as non-text
/// (hex fallback for non-UTF-8 bytes), for the unit tests of the rendering rules.
#[cfg(test)]
fn interpolate_emulated_sql(
    sql: &str,
    values: &[Value],
    national: &[bool],
    no_backslash_escape: bool,
    charset: &str,
) -> Result<String, String> {
    interpolate_emulated_bytes(sql.as_bytes(), values, national, &[], no_backslash_escape, charset)
        .map(|out| String::from_utf8_lossy(&out).into_owned())
}

/// Applies the prelude's packed `Pdo\Mysql::ATTR_SSL_*` config to `opts`, enabling
/// rustls TLS for the connection. The default build enables mysql 28's ring-backed
/// `mysql-tls` feature. Without SSL config or cipher restrictions, leaves `opts`
/// untouched (plaintext).
#[cfg(feature = "mysql-tls")]
fn apply_ssl_opts(
    opts: OptsBuilder,
    ssl_config: &str,
    cipher: Option<&str>,
) -> Result<OptsBuilder, String> {
    if ssl_config.is_empty() && cipher.is_none() {
        return Ok(opts);
    }
    Ok(opts.ssl_opts(tls::parse_ssl_config(ssl_config, cipher)?))
}

/// Owns a temporary PEM bundle assembled from MySQL's CA file/directory options.
///
/// The mysql crate reads the path while `Conn::new` builds its rustls connector,
/// so the bundle only needs to survive that call and is removed automatically
/// afterwards, including on connection failure.
struct TemporaryCaBundle {
    path: PathBuf,
}

impl Drop for TemporaryCaBundle {
    /// Removes the private bundle created for one connection attempt.
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

/// Combines `ATTR_SSL_CA` and every PEM certificate in `ATTR_SSL_CAPATH`.
///
/// libmysqlclient accepts a CA file and an OpenSSL hashed CA directory. Rustls
/// accepts a multi-certificate PEM file instead, so concatenating the directory's
/// certificates preserves the same trust-anchor semantics without weakening
/// verification. Returns the rewritten SSL config plus an owner for the temporary
/// bundle when a directory was requested.
fn normalize_ssl_ca_sources(
    ssl_config: &str,
    ca_path: Option<&std::path::Path>,
) -> Result<(String, Option<TemporaryCaBundle>), String> {
    let Some(ca_path) = ca_path else {
        return Ok((ssl_config.to_string(), None));
    };
    let canonical = ca_path.canonicalize().map_err(|error| {
        format!(
            "Pdo\\Mysql::ATTR_SSL_CAPATH '{}': {error}",
            ca_path.display()
        )
    })?;
    if !canonical.is_dir() {
        return Err(format!(
            "Pdo\\Mysql::ATTR_SSL_CAPATH '{}' is not a directory",
            canonical.display()
        ));
    }

    let mut pem = Vec::new();
    for pair in ssl_config.split(';').filter(|pair| !pair.is_empty()) {
        if let Some(("ca", value)) = pair.split_once('=') {
            let bytes = fs::read(value)
                .map_err(|error| format!("Pdo\\Mysql::ATTR_SSL_CA '{value}': {error}"))?;
            append_pem_certificates(&mut pem, &bytes);
        }
    }

    let mut entries = fs::read_dir(&canonical)
        .map_err(|error| format!("Pdo\\Mysql::ATTR_SSL_CAPATH '{}': {error}", canonical.display()))?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|error| format!("Pdo\\Mysql::ATTR_SSL_CAPATH '{}': {error}", canonical.display()))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let metadata = entry.metadata().map_err(|error| {
            format!(
                "Pdo\\Mysql::ATTR_SSL_CAPATH '{}': {error}",
                entry.path().display()
            )
        })?;
        // OpenSSL-style CA directories commonly contain c_rehash symlinks; the
        // selected directory is trusted configuration, so follow them to files.
        if !metadata.is_file() {
            continue;
        }
        let bytes = fs::read(entry.path()).map_err(|error| {
            format!(
                "Pdo\\Mysql::ATTR_SSL_CAPATH '{}': {error}",
                entry.path().display()
            )
        })?;
        append_pem_certificates(&mut pem, &bytes);
    }
    if pem.is_empty() {
        return Err(format!(
            "Pdo\\Mysql::ATTR_SSL_CAPATH '{}' contains no PEM certificates",
            canonical.display()
        ));
    }

    static NEXT_BUNDLE_ID: AtomicU64 = AtomicU64::new(1);
    let id = NEXT_BUNDLE_ID.fetch_add(1, Ordering::Relaxed);
    let path = std::env::temp_dir().join(format!(
        "elephc-pdo-mysql-ca-{}-{id}.pem",
        std::process::id()
    ));
    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|error| format!("cannot create MySQL CA bundle '{}': {error}", path.display()))?;
    file.write_all(&pem)
        .map_err(|error| format!("cannot write MySQL CA bundle '{}': {error}", path.display()))?;

    let rewritten = ssl_config
        .split(';')
        .filter(|pair| !pair.is_empty())
        .filter(|pair| !matches!(pair.split_once('='), Some(("ca", _))))
        .fold(format!("ca={};", path.display()), |mut config, pair| {
            config.push_str(pair);
            config.push(';');
            config
        });
    Ok((rewritten, Some(TemporaryCaBundle { path })))
}

/// Appends a PEM source when it contains at least one certificate block.
fn append_pem_certificates(output: &mut Vec<u8>, source: &[u8]) {
    if !source
        .windows(b"-----BEGIN CERTIFICATE-----".len())
        .any(|window| window == b"-----BEGIN CERTIFICATE-----")
    {
        return;
    }
    output.extend_from_slice(source);
    if !source.ends_with(b"\n") {
        output.push(b'\n');
    }
}

/// A custom build without `mysql-tls` has no MySQL TLS backend linked. Rather than
/// silently downgrade a program that asked for TLS to a plaintext connection, a
/// SSL config or a cipher restriction fails loudly; without either, connects normally.
#[cfg(not(feature = "mysql-tls"))]
fn apply_ssl_opts(
    opts: OptsBuilder,
    ssl_config: &str,
    cipher: Option<&str>,
) -> Result<OptsBuilder, String> {
    if ssl_config.is_empty() && cipher.is_none() {
        return Ok(opts);
    }
    Err("mysql TLS (Pdo\\Mysql::ATTR_SSL_*) was requested but requires the \
         `mysql-tls` feature, which was not compiled in (rebuild elephc-pdo with \
         --features mysql-tls)"
        .to_string())
}

impl MyConn {
    /// Connects to MySQL/MariaDB for a `mysql:` DSN. `init_command` (P1-9), when
    /// non-empty, is one SQL statement run by the server immediately after
    /// authentication on every (re)connect — the bridge-level minimal wiring for
    /// `Pdo\Mysql::ATTR_INIT_COMMAND` (Doctrine/Laravel commonly set `SET NAMES
    /// utf8mb4` or a `sql_mode` here). It travels as its own parameter rather than
    /// a DSN `key=value` pair because the DSN parser splits on `;`, which a
    /// realistic init command (e.g. two statements) could contain. A DSN
    /// `charset=` key (P2-3) becomes its own `SET NAMES <charset>` statement, run
    /// before `init_command` so an explicit `ATTR_INIT_COMMAND` can still issue
    /// its own `SET NAMES`/`sql_mode` afterwards in the same session.
    ///
    /// `ssl_config` is the prelude's packed serialization of the
    /// `Pdo\Mysql::ATTR_SSL_*` constructor options (`ca=…;cert=…;key=…;verify=…`);
    /// an empty string means no TLS. It is honored when the default `mysql-tls`
    /// feature is compiled in (see [`apply_ssl_opts`]).
    ///
    /// `found_rows` is the `Pdo\Mysql::ATTR_FOUND_ROWS` constructor option
    /// (F-MY-06): it adds `CLIENT_FOUND_ROWS` to the capabilities negotiated in the
    /// handshake, so an UPDATE's `rowCount()` reports the rows its WHERE clause
    /// MATCHED rather than the rows it actually CHANGED. It can only be applied at
    /// connect time (see [`build_opts`]). Returns the connection or an error message
    /// for `last_open_error`.
    pub fn open(
        dsn: &str,
        init_command: &str,
        ssl_config: &str,
        found_rows: bool,
        driver_config: &str,
    ) -> Result<MyConn, String> {
        let driver_options = parse_driver_options(driver_config)?;
        let (mut opts, charset) =
            build_opts(dsn, found_rows, driver_options.ignore_space)?;
        let (ssl_config, _ca_bundle) =
            normalize_ssl_ca_sources(ssl_config, driver_options.ssl_ca_path.as_deref())?;
        if let Some(public_key) = driver_options.server_public_key.clone() {
            opts = opts.server_key_path(Some(public_key));
        }
        opts = apply_ssl_opts(opts, &ssl_config, driver_options.ssl_cipher.as_deref())?;
        if driver_options.compress {
            opts = opts.compress(Some(mysql::Compression::default()));
        }
        opts = opts
            .multi_statements(driver_options.handshake_multi_statements)
            .mariadb_extensions(driver_options.mariadb_extensions);
        if !driver_options.stmt_cache {
            opts = opts.stmt_cache_size(0);
        }
        if let Some(secs) = driver_options.io_timeout_secs {
            // mysqlnd applies MYSQLI_OPT_READ_TIMEOUT to the socket stream, so a
            // stalled server fails the read (and a stalled write) instead of hanging.
            opts = opts
                .read_timeout(Some(Duration::from_secs(secs)))
                .write_timeout(Some(Duration::from_secs(secs)));
        }
        opts = opts.local_infile_handler(Some(local_infile_handler(
            driver_options.local_infile,
            driver_options.local_infile_directory.clone(),
        )));
        // Seed the tracked charset: the handshake negotiates utf8mb4, overridden
        // by an explicit DSN charset= and then by any SET NAMES the init command
        // issues (Doctrine/Laravel `SET NAMES utf8mb4`, or a multibyte charset).
        let mut current_charset = charset.clone().unwrap_or_else(|| "utf8mb4".to_string());
        let mut init_statements: Vec<String> = Vec::new();
        if let Some(cs) = charset {
            init_statements.push(format!("SET NAMES {cs}"));
        }
        if !init_command.is_empty() {
            if let Some(cs) = charset_after_set_names(init_command) {
                current_charset = cs;
            }
            init_statements.push(init_command.to_string());
        }
        if !init_statements.is_empty() {
            opts = opts.init(init_statements);
        }
        let resolved_opts: mysql::Opts = opts.clone().into();
        let host_info = match resolved_opts.get_socket() {
            Some(_) => "Localhost via UNIX socket".to_string(),
            None => format!("{} via TCP/IP", resolved_opts.get_ip_or_hostname()),
        };
        let conn = Conn::new(opts).map_err(|e| e.to_string())?;
        let server_version = conn.server_version();
        let io_counters = conn.io_counters();
        Ok(MyConn {
            conn: MyClientSlot(Some(conn)),
            io_counters,
            host_info,
            changes: 0,
            errmsg: String::new(),
            errcode: 0,
            sqlstate: "00000".to_string(),
            last_id: 0,
            autocommit: true,
            fetch_table_names: false,
            buffered_query: driver_options.buffered_query,
            multi_statements: driver_options.multi_statements,
            lazy_rowsets: driver_options.lazy_rowsets,
            closes_statements: !driver_options.stmt_cache,
            unbuffered_active: false,
            warning_count: 0,
            in_transaction: false,
            current_charset,
            api_charset: None,
            server_version,
            active_stream: None,
            async_query: None,
            next_stream_id: 0,
            #[cfg(unix)]
            worker_socket: None,
            lost: false,
        })
    }

    /// Changes the default buffering mode used by statements prepared after this
    /// call, matching `Pdo\Mysql::ATTR_USE_BUFFERED_QUERY`'s connection attribute.
    pub fn set_buffered_query(&mut self, buffered: bool) -> i64 {
        self.buffered_query = buffered;
        1
    }

    /// Returns the current `ATTR_USE_BUFFERED_QUERY` default.
    pub fn buffered_query(&self) -> i64 {
        self.buffered_query as i64
    }

    /// Records mysqlnd's 2014/HY000 connection-busy diagnostic and returns false
    /// while an unbuffered statement still owns unread rows, or while a pending
    /// MYSQLI_ASYNC query's worker owns the client (whose slot must not be
    /// dereferenced). A reap, which has already taken the async query, still builds its
    /// statement before the worker's stream is installed, so it passes.
    fn ensure_not_busy(&mut self) -> bool {
        if !self.unbuffered_active {
            return !(self.async_query.is_some() && self.client_unavailable());
        }
        self.sqlstate = "HY000".to_string();
        self.errcode = 2014;
        self.errmsg = "Cannot execute queries while other unbuffered queries are active. Consider using PDOStatement::fetchAll(). Alternatively, if your code is only ever going to run against mysql, you may enable query buffering by setting the PDO::MYSQL_ATTR_USE_BUFFERED_QUERY attribute.".to_string();
        false
    }

    /// Records mysqlnd's 2014 and returns true while an unbuffered stream or an async
    /// worker owns the client, so a command that needs the wire (a cursor's
    /// `COM_STMT_FETCH`) fails instead of dereferencing the empty client slot.
    fn client_unavailable(&mut self) -> bool {
        if self.conn.0.is_some() {
            return false;
        }
        self.sqlstate = "HY000".to_string();
        self.errcode = 2014;
        self.errmsg = "Commands out of sync; you can't run this command now".to_string();
        true
    }

    /// Restores a worker-owned client and refreshes connection properties that
    /// may have changed while its statement ran.
    fn restore_stream_client(&mut self, conn: Conn, warnings: u16) {
        self.server_version = conn.server_version();
        self.warning_count = warnings;
        self.conn.0 = Some(conn);
        #[cfg(unix)]
        {
            self.worker_socket = None;
        }
    }

    /// Stops the active worker and recovers its client for close/reset paths.
    fn finish_active_stream(&mut self) {
        let Some(mut active) = self.active_stream.take() else {
            return;
        };
        let _ = active.commands.send(MyStreamCommand::Close);
        while let Ok(response) = active.responses.recv() {
            match response {
                MyStreamResponse::Finished(conn, warnings) => {
                    self.restore_stream_client(conn, warnings);
                    break;
                }
                MyStreamResponse::Failed(conn, error) => {
                    let warnings = conn.warnings();
                    self.restore_stream_client(conn, warnings);
                    self.record_mysql_error(&error);
                    break;
                }
                MyStreamResponse::Rowset(..)
                | MyStreamResponse::Row(_)
                | MyStreamResponse::RowsetEnd(_) => {}
            }
        }
        if let Some(worker) = active.worker.take() {
            let _ = worker.join();
        }
        self.unbuffered_active = false;
    }

    /// Finishes the active stream only when it belongs to `id`.
    fn finish_stream(&mut self, id: u64) {
        if self.active_stream.as_ref().map(|stream| stream.id) == Some(id) {
            self.finish_active_stream();
        }
    }

    /// Installs a newly spawned worker and waits for its first result-set metadata.
    fn activate_stream(
        &mut self,
        commands: mpsc::Sender<MyStreamCommand>,
        responses: mpsc::Receiver<MyStreamResponse>,
        worker: JoinHandle<()>,
    ) -> Result<(u64, MyRowset), i64> {
        self.next_stream_id = self.next_stream_id.wrapping_add(1).max(1);
        let id = self.next_stream_id;
        let mut active = MyActiveStream {
            id,
            commands,
            responses,
            worker: Some(worker),
            more_sets: false,
            info: String::new(),
        };
        match active.responses.recv() {
            Ok(MyStreamResponse::Rowset(rowset, more, info)) => {
                active.more_sets = more.unwrap_or(false);
                active.info = info;
                self.active_stream = Some(active);
                self.unbuffered_active = true;
                Ok((id, rowset))
            }
            Ok(MyStreamResponse::Finished(conn, warnings)) => {
                self.restore_stream_client(conn, warnings);
                if let Some(worker) = active.worker.take() {
                    let _ = worker.join();
                }
                Err(-1)
            }
            Ok(MyStreamResponse::Failed(conn, error)) => {
                let warnings = conn.warnings();
                self.restore_stream_client(conn, warnings);
                self.record_mysql_error(&error);
                if let Some(worker) = active.worker.take() {
                    let _ = worker.join();
                }
                Err(-1)
            }
            Ok(MyStreamResponse::Row(_) | MyStreamResponse::RowsetEnd(_)) | Err(_) => {
                if let Some(worker) = active.worker.take() {
                    let _ = worker.join();
                }
                self.sqlstate = "HY000".to_string();
                self.errcode = 1;
                self.errmsg = "MySQL unbuffered query worker terminated unexpectedly".to_string();
                Err(-1)
            }
        }
    }

    /// Starts an unbuffered prepared-statement worker.
    fn start_native_stream(
        &mut self,
        statement: Statement,
        values: Vec<Value>,
    ) -> Result<(u64, MyRowset), i64> {
        let Some(conn) = self.conn.0.take() else {
            return Err(-1);
        };
        // Handshake version read while the worker owns the client.
        self.server_version = conn.server_version();
        #[cfg(unix)]
        {
            self.worker_socket = Some(std::os::unix::io::AsRawFd::as_raw_fd(&conn));
        }
        let fetch_table_names = self.fetch_table_names;
        let (command_tx, command_rx) = mpsc::channel();
        let (response_tx, response_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_mysql_native_stream(
                conn,
                statement,
                values,
                fetch_table_names,
                command_rx,
                response_tx,
            );
        });
        self.activate_stream(command_tx, response_rx, worker)
    }

    /// Starts an unbuffered text-protocol worker for emulated prepares.
    fn start_text_stream(&mut self, sql: Vec<u8>) -> Result<(u64, MyRowset), i64> {
        let Some(conn) = self.conn.0.take() else {
            return Err(-1);
        };
        // Handshake version read while the worker owns the client.
        self.server_version = conn.server_version();
        #[cfg(unix)]
        {
            self.worker_socket = Some(std::os::unix::io::AsRawFd::as_raw_fd(&conn));
        }
        let fetch_table_names = self.fetch_table_names;
        let (command_tx, command_rx) = mpsc::channel();
        let (response_tx, response_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_mysql_text_stream(
                conn,
                sql,
                fetch_table_names,
                command_rx,
                response_tx,
            );
        });
        self.activate_stream(command_tx, response_rx, worker)
    }

    /// Whether the active stream `id`'s last ended set announced more result sets.
    fn stream_more_sets(&self, id: u64) -> bool {
        self.active_stream
            .as_ref()
            .is_some_and(|active| active.id == id && active.more_sets)
    }

    /// Requests one row from the active result set.
    fn next_stream_row(&mut self, id: u64) -> Result<Option<Vec<Cell>>, i64> {
        let Some(active) = self.active_stream.as_mut() else {
            return Ok(None);
        };
        if active.id != id {
            return Ok(None);
        }
        if active.commands.send(MyStreamCommand::Next).is_err() {
            return Err(-1);
        }
        match active.responses.recv() {
            Ok(MyStreamResponse::Row(row)) => Ok(Some(row)),
            Ok(MyStreamResponse::RowsetEnd(more)) => {
                active.more_sets = more;
                Ok(None)
            }
            Ok(MyStreamResponse::Failed(conn, error)) => {
                let warnings = conn.warnings();
                self.restore_stream_client(conn, warnings);
                self.record_mysql_error(&error);
                let mut active = self.active_stream.take().expect("active stream disappeared");
                if let Some(worker) = active.worker.take() {
                    let _ = worker.join();
                }
                self.unbuffered_active = false;
                Err(-1)
            }
            Ok(MyStreamResponse::Finished(conn, warnings)) => {
                self.restore_stream_client(conn, warnings);
                let mut active = self.active_stream.take().expect("active stream disappeared");
                if let Some(worker) = active.worker.take() {
                    let _ = worker.join();
                }
                self.unbuffered_active = false;
                Ok(None)
            }
            Ok(MyStreamResponse::Rowset(..)) | Err(_) => Err(-1),
        }
    }

    /// Activates the next protocol result set, or recovers the connection at EOF.
    fn next_stream_rowset(&mut self, id: u64) -> Result<Option<MyRowset>, i64> {
        let Some(active) = self.active_stream.as_mut() else {
            return Ok(None);
        };
        if active.id != id {
            return Ok(None);
        }
        // The worker waits at a set boundary until asked: mysqlnd too reads the next
        // set's header and metadata only when the client advances.
        if active.commands.send(MyStreamCommand::NextSet).is_err() {
            return Err(-1);
        }
        match active.responses.recv() {
            Ok(MyStreamResponse::Rowset(rowset, more, info)) => {
                active.more_sets = more.unwrap_or(false);
                active.info = info;
                Ok(Some(rowset))
            }
            Ok(MyStreamResponse::Finished(conn, warnings)) => {
                self.restore_stream_client(conn, warnings);
                let mut active = self.active_stream.take().expect("active stream disappeared");
                if let Some(worker) = active.worker.take() {
                    let _ = worker.join();
                }
                self.unbuffered_active = false;
                Ok(None)
            }
            Ok(MyStreamResponse::Failed(conn, error)) => {
                let warnings = conn.warnings();
                self.restore_stream_client(conn, warnings);
                self.record_mysql_error(&error);
                let mut active = self.active_stream.take().expect("active stream disappeared");
                if let Some(worker) = active.worker.take() {
                    let _ = worker.join();
                }
                self.unbuffered_active = false;
                Err(-1)
            }
            Ok(MyStreamResponse::Row(_) | MyStreamResponse::RowsetEnd(_)) | Err(_) => Err(-1),
        }
    }

    /// Records the AUTO_INCREMENT id from the just-run statement when it is
    /// non-zero, so `lastInsertId()` survives an intervening non-INSERT query.
    /// Stored without a lossy cast (P2-2's sibling gap) so a `BIGINT UNSIGNED`
    /// AUTO_INCREMENT id above `i64::MAX` still round-trips through
    /// `last_insert_id_text`.
    fn note_last_id(&mut self, id: Option<u64>) {
        if let Some(id) = id {
            if id != 0 {
                self.last_id = id;
            }
        }
    }

    /// Updates transaction and charset bookkeeping from a successfully executed
    /// SQL command (a `SET NAMES` shifts the live charset used for escaping).
    fn note_transaction_sql(&mut self, sql: &str) {
        self.in_transaction = transaction_state_after_sql(sql, self.in_transaction, self.autocommit);
        if let Some(cs) = charset_after_set_names(sql) {
            self.current_charset = cs;
        }
    }

    /// The connection's live session charset name, for charset-aware escaping.
    pub fn charset(&self) -> &str {
        &self.current_charset
    }

    /// Runs a statement with no result rows (`PDO::exec`), returning the affected
    /// row count or `-1` on error.
    pub fn exec(&mut self, sql: &[u8]) -> i64 {
        if !self.ensure_not_busy() {
            return -1;
        }
        let no_backslash_escape = self.no_backslash_escape();
        if !self.multi_statements && sql_has_multiple_statements(sql, no_backslash_escape, self.charset()) {
            self.sqlstate = "42000".to_string();
            self.errcode = 1064;
            self.errmsg = "Multiple statements are disabled for this connection".to_string();
            return -1;
        }
        // Collect the outcome into owned values first so the `&mut self.conn`
        // borrow held by the query result ends before the connection bookkeeping
        // fields are written below.
        let outcome: Result<(i64, Option<u64>), mysql::Error> = match self.conn.query_iter_bytes(sql) {
            Ok(mut res) => {
                // P0-B: `last_insert_id`/`affected_rows` read the CURRENT result
                // set's OK packet, which only exists while the state machine is
                // still on that set. The first `.next()` call below on an
                // empty-result (DDL/DML) query advances the state straight to
                // `Done` (no OK packet), so `affected_rows()` read AFTER the
                // drain loop always returns 0. Capture both here, immediately
                // after the query succeeds and before draining, so the real
                // counts survive the state transition (verified live on
                // MariaDB 11: reading before the drain gives the correct count,
                // after gives 0).
                let last = res.last_insert_id();
                let affected = res.affected_rows() as i64;
                // Drain any result set (a SELECT run through exec() has rows; DDL
                // and DML have none) so the connection is ready for the next call.
                for row in res.by_ref() {
                    if row.is_err() {
                        break;
                    }
                }
                Ok((affected, last))
            }
            Err(e) => Err(e),
        };
        let warnings = self.conn.warnings();
        match outcome {
            Ok((affected, last)) => {
                self.note_last_id(last);
                self.changes = affected;
                self.errcode = 0;
                self.sqlstate = "00000".to_string();
                self.warning_count = warnings;
                self.note_transaction_sql(&lossy(sql));
                affected
            }
            Err(e) => {
                self.record_mysql_error(&e);
                -1
            }
        }
    }

    /// Runs a bare transaction-control statement, returning `1`/`0`.
    pub fn exec_simple(&mut self, sql: &str) -> i64 {
        if !self.ensure_not_busy() {
            return 0;
        }
        match self.conn.query_drop(sql) {
            Ok(()) => {
                self.note_transaction_sql(sql);
                1
            }
            Err(e) => {
                self.record_mysql_error(&e);
                0
            }
        }
    }

    /// Enables or disables MySQL session autocommit. An unchanged value is a
    /// successful no-op; a server error leaves the stored state unchanged.
    pub fn set_autocommit(&mut self, enabled: bool) -> i64 {
        if !self.ensure_not_busy() {
            return 0;
        }
        if self.autocommit == enabled {
            return 1;
        }
        let sql = if enabled {
            "SET autocommit=1"
        } else {
            "SET autocommit=0"
        };
        match self.conn.query_drop(sql) {
            Ok(()) => {
                self.autocommit = enabled;
                if enabled {
                    self.in_transaction = false;
                }
                self.errcode = 0;
                self.sqlstate = "00000".to_string();
                1
            }
            Err(error) => {
                self.record_mysql_error(&error);
                0
            }
        }
    }

    /// Returns the last inserted AUTO_INCREMENT id. MySQL ignores the sequence
    /// name argument (it is a PostgreSQL/Oracle concept). Matches the bridge's
    /// `i64` ABI (`elephc_pdo_last_insert_id`): a `BIGINT UNSIGNED` id above
    /// `i64::MAX` still wraps through this accessor — `last_insert_id_text` is
    /// the precision-preserving one (mirroring PostgreSQL's own text accessor).
    pub fn last_insert_id(&self, _name: Option<&str>) -> i64 {
        self.last_id as i64
    }

    /// Like `last_insert_id`, but renders the id as decimal text without the
    /// lossy `i64` cast (P2-2's sibling gap), so a `BIGINT UNSIGNED`
    /// AUTO_INCREMENT id above `i64::MAX` round-trips exactly. MySQL ignores the
    /// sequence name argument, matching `last_insert_id`.
    pub fn last_insert_id_text(&self, _name: Option<&str>) -> String {
        self.last_id.to_string()
    }

    /// Returns the MySQL/MariaDB server's reported version (`MAJOR.MINOR.PATCH`),
    /// parsed from the handshake by the `mysql` client.
    pub fn server_version(&self) -> String {
        let (major, minor, patch) = self.server_version;
        format!("{major}.{minor}.{patch}")
    }

    /// Returns the pure-Rust MySQL client implementation and its pinned crate
    /// version. Unlike php-src there is no mysqlnd/libmysql client library in the
    /// standalone binary, so reporting the linked client crate is the truthful
    /// equivalent of `mysql_get_client_info()`.
    pub fn client_version(&self) -> String {
        MYSQL_CLIENT_INFO.to_string()
    }

    /// Returns the connection transport description in the same shape as
    /// php-src's `mysql_get_host_info()` result.
    pub fn connection_status(&self) -> String {
        self.host_info.clone()
    }

    /// Pings an idle client; an active row worker already proves the connection
    /// is live enough to remain a valid persistent handle.
    pub fn is_alive(&mut self) -> bool {
        // A row worker or a MYSQLI_ASYNC worker owns the client: the link is busy for a
        // live owner, not dead, so it must not be pinged (its client slot is empty) nor
        // evicted. A link whose last owner closes it with a pending async query is
        // evicted at release instead (`release_connection`).
        if self.active_stream.is_some() || self.async_query.is_some() || self.conn.0.is_none() {
            return true;
        }
        self.conn.ping().is_ok()
    }

    /// Whether a MYSQLI_ASYNC query is still in flight (not reaped) on this link.
    pub fn has_pending_async(&self) -> bool {
        self.async_query.is_some()
    }

    /// Shuts the transport down while a stream or async worker owns the client, as
    /// mysqlnd closes the socket of a link closed in the middle of a result: the
    /// worker's pending read (or the drain of the unread rows) fails at once, so the
    /// close that follows does not wait for the server. No-op on an idle link.
    pub fn cancel_transport(&mut self) {
        #[cfg(unix)]
        if let (Some(fd), None) = (self.worker_socket, self.conn.0.as_ref()) {
            shutdown_socket(fd);
        }
    }

    /// Updates the live `PDO::ATTR_FETCH_TABLE_NAMES` setting.
    pub fn set_fetch_table_names(&mut self, enabled: bool) {
        self.fetch_table_names = enabled;
    }

    /// Sends a real `COM_STATISTICS` and returns the server's status line ("Uptime: …
    /// Threads: …"), backing mysqli's `stat()` and PDO's `ATTR_SERVER_INFO` like mysqlnd's
    /// `mysql_stat()`. Empty when the client is busy or the command fails (error recorded).
    pub fn server_info(&mut self) -> String {
        if !self.ensure_not_busy() {
            return String::new();
        }
        match self.conn.statistics() {
            Ok(line) => line,
            Err(error) => {
                self.record_mysql_error(&error);
                String::new()
            }
        }
    }


    /// Returns the warning count captured from the final OK/EOF packet of the last
    /// completed operation, including SELECT and prepared-statement results.
    pub fn warning_count(&self) -> i64 {
        if self.conn.0.is_none() {
            // A streaming worker owns the client (mysqli_stmt rows on the server):
            // report the warnings of the metadata EOF it already read, like mysqlnd.
            return self.io_counters.last_warnings() as i64;
        }
        self.warning_count as i64
    }

    /// Returns whether the connection's current session has `NO_BACKSLASH_ESCAPES`
    /// active in its `sql_mode` (backslash is then a literal character in a string
    /// literal, so backslash-escaping a quoted value is unsafe there —
    /// `PDO::quote()`'s MySQL branch falls back to `''`-doubling only in that case,
    /// P1-f). The `mysql` crate already tracks this from the connection's session
    /// state (`Conn::no_backslash_escape`), so no extra query is needed here. While a worker
    /// owns the client, the status flags of the last OK/EOF packet it read are used, like
    /// mysqlnd's `upsert_status`: a `SET sql_mode` earlier in a streamed batch counts as soon
    /// as its OK packet arrived.
    pub fn no_backslash_escape(&self) -> bool {
        match self.conn.0.as_ref() {
            Some(client) => client.no_backslash_escape(),
            None => self.io_counters.last_status() & 0x0200 != 0,
        }
    }

    /// Returns the server's connection (thread) id from the handshake, so
    /// `mysqli::thread_id` / `mysqli_thread_id()` need no `SELECT CONNECTION_ID()`
    /// round-trip (php reads it from the handshake too). `0` when the client is
    /// momentarily owned by an unbuffered stream or the handle is unknown.
    pub fn thread_id(&self) -> i64 {
        self.conn
            .0
            .as_ref()
            .map(|c| i64::from(c.connection_id()))
            .unwrap_or(0)
    }

    /// Starts a MYSQLI_ASYNC query: the client moves to a worker thread that runs `sql`, so
    /// the caller returns at once. The worker reads only the first set's metadata and then
    /// streams on demand in both result modes (`unbuffered` is MYSQLI_USE_RESULT; the prelude
    /// buffers a MYSQLI_STORE_RESULT set at reap). `1` when sent, `-1` (mysqlnd's 2014
    /// recorded) when the connection is busy with a stream or another async query.
    pub fn async_send(&mut self, sql: &[u8], unbuffered: bool) -> i64 {
        if self.active_stream.is_some() || self.async_query.is_some() || self.unbuffered_active {
            self.sqlstate = "HY000".to_string();
            self.errcode = 2014;
            self.errmsg = "Commands out of sync; you can't run this command now".to_string();
            return -1;
        }
        if self.lost {
            // mysqlnd refuses a lost session before sending anything.
            self.sqlstate = "HY000".to_string();
            self.errcode = 2006;
            self.errmsg = "MySQL server has gone away".to_string();
            return -2;
        }
        let Some(mut client) = self.conn.0.take() else {
            self.sqlstate = "HY000".to_string();
            self.errcode = 2014;
            self.errmsg = "Commands out of sync; you can't run this command now".to_string();
            return -1;
        };
        self.server_version = client.server_version();
        // The command is written here, like mysqlnd's send phase: a write failure is this
        // call's error and the statistics count it at once; the worker only reads.
        if let Err(error) = client.send_query_bytes(sql) {
            self.conn.0 = Some(client);
            self.record_mysql_error(&error);
            return -1;
        }
        #[cfg(unix)]
        let socket = std::os::unix::io::AsRawFd::as_raw_fd(&client);
        #[cfg(unix)]
        {
            self.worker_socket = Some(socket);
        }
        let done: AsyncReady = Arc::new((Mutex::new(false), Condvar::new()));
        let signal = Arc::clone(&done);
        let fetch_table_names = self.fetch_table_names;
        // Both result modes stream: the prelude buffers a MYSQLI_STORE_RESULT set at reap
        // (`unbuffered` only tells it which result to build).
        let _ = unbuffered;
        let (command_tx, command_rx) = mpsc::channel();
        let (response_tx, response_rx) = mpsc::channel();
        let worker = std::thread::spawn(move || {
            run_mysql_async_text_stream(
                client,
                fetch_table_names,
                command_rx,
                response_tx,
                signal,
            );
        });
        let work = MyAsyncWork::Streaming {
            commands: command_tx,
            responses: response_rx,
            worker,
        };
        self.async_query = Some(MyAsyncQuery {
            sql: sql.to_vec(),
            work,
            done,
            #[cfg(unix)]
            socket,
        });
        self.errcode = 0;
        self.sqlstate = "00000".to_string();
        1
    }

    /// Returns the completion signal of the in-flight async query, if any, so a poller can
    /// wait on it WITHOUT holding the connection registry lock.
    pub fn async_signal(&self) -> Option<AsyncReady> {
        self.async_query.as_ref().map(|query| Arc::clone(&query.done))
    }

    /// Collects the async query's outcome into a fresh executed text statement: the worker
    /// becomes the connection's active stream, so the statement reads rows (and later sets)
    /// from the server on demand and the link stays busy until it is consumed or freed.
    /// `Err(())` (error recorded on the connection) when the query failed or none was in
    /// flight.
    pub fn async_reap(&mut self) -> Result<MyStmt, ()> {
        let Some(query) = self.async_query.take() else {
            self.sqlstate = "HY000".to_string();
            self.errcode = 2014;
            self.errmsg = "Commands out of sync; you can't run this command now".to_string();
            return Err(());
        };
        let MyAsyncWork::Streaming {
            commands,
            responses,
            worker,
        } = query.work;
        self.reap_async_stream(&query.sql, commands, responses, worker)
    }

    /// Installs a reaped MYSQLI_ASYNC worker as the active stream of a fresh unbuffered
    /// text statement. A failed query restores the client and records its error.
    fn reap_async_stream(
        &mut self,
        sql: &[u8],
        commands: mpsc::Sender<MyStreamCommand>,
        responses: mpsc::Receiver<MyStreamResponse>,
        worker: JoinHandle<()>,
    ) -> Result<MyStmt, ()> {
        // Built before the stream is installed: a raw text statement runs no command and
        // parses no placeholders (the server already answered the query as written), and
        // the busy guard must not see the stream this statement is about to own.
        let mut stmt = match self.prepare_text(sql) {
            Ok(stmt) => stmt,
            Err(_) => {
                // Never strand the worker-owned client: take the stream over and finish it.
                if self.activate_stream(commands, responses, worker).is_ok() {
                    self.finish_active_stream();
                }
                return Err(());
            }
        };
        let (stream_id, rowset) = self.activate_stream(commands, responses, worker).map_err(|_| ())?;
        stmt.buffered = false;
        stmt.stream_id = Some(stream_id);
        stmt.remaining_rowsets.clear();
        stmt.install_rowset(self, rowset);
        self.note_transaction_sql(&lossy(sql));
        self.errcode = 0;
        self.sqlstate = "00000".to_string();
        Ok(stmt)
    }

    /// Discards an in-flight async query when the connection closes, so the client is never
    /// stranded on the worker thread. Like mysqlnd, which closes the socket of a link with a
    /// pending query, the socket is shut down first: the worker's read fails at once instead
    /// of waiting for the server to finish the query.
    fn finish_async(&mut self) {
        let Some(query) = self.async_query.take() else {
            return;
        };
        #[cfg(unix)]
        shutdown_socket(query.socket);
        match query.work {
            MyAsyncWork::Streaming {
                commands,
                responses,
                worker,
            } => {
                if self.activate_stream(commands, responses, worker).is_ok() {
                    self.finish_active_stream();
                }
            }
        }
    }

    /// Returns wire statistic `which` (an index into `mysql::IO_STAT_NAMES`) of this
    /// connection.
    pub fn io_stat(&self, which: i64) -> i64 {
        io_counter(&self.io_counters, which)
    }

    /// Returns the server status flags of the last OK/EOF packet (mysqli's
    /// `MYSQLI_REPORT_INDEX` reads `SERVER_QUERY_NO_[GOOD_]INDEX_USED` from them); `0` while a
    /// worker owns the client.
    pub fn server_status(&self) -> i64 {
        match self.conn.0.as_ref() {
            Some(c) => i64::from(c.status_flags().bits()),
            // A streaming worker owns the client: the last OK/EOF it read (a
            // result set's metadata EOF) still carries the flags.
            None => self.io_counters.last_status() as i64,
        }
    }

    /// Sends `COM_REFRESH` with the `REFRESH_*` bitmask, backing `mysqli::refresh()`.
    /// `1` on success, `-1` with the error recorded.
    pub fn refresh(&mut self, options: i64) -> i64 {
        if !self.ensure_not_busy() {
            return -1;
        }
        match self.conn.refresh(options as u8) {
            Ok(()) => {
                self.errcode = 0;
                self.sqlstate = "00000".to_string();
                1
            }
            Err(error) => {
                self.record_mysql_error(&error);
                -1
            }
        }
    }

    /// Sends `COM_INIT_DB`, backing `mysqli::select_db()` (mysqlnd changes the default
    /// schema with the protocol command, not a `USE` statement). `1` on success, `-1` with
    /// the error recorded.
    pub fn init_db(&mut self, schema: &str) -> i64 {
        if !self.ensure_not_busy() {
            return -1;
        }
        match self.conn.select_db(schema) {
            Ok(()) => {
                self.errcode = 0;
                self.sqlstate = "00000".to_string();
                1
            }
            Err(error) => {
                self.record_mysql_error(&error);
                -1
            }
        }
    }

    /// Sends `COM_PROCESS_KILL` for connection `id`, backing `mysqli::kill()`. A connection
    /// killing itself does not wait for the reply (the server drops the link), like mysqlnd.
    /// `1` on success, `-1` with the error recorded (MySQL 8.4 removed the command and
    /// answers "Unknown command").
    pub fn process_kill(&mut self, id: i64) -> i64 {
        if !self.ensure_not_busy() {
            return -1;
        }
        let Ok(target) = u32::try_from(id) else {
            return -1;
        };
        let own = u64::from(target) == u64::from(self.conn.connection_id());
        match self.conn.process_kill(target, !own) {
            Ok(()) => {
                self.errcode = 0;
                self.sqlstate = "00000".to_string();
                1
            }
            Err(error) => {
                self.record_mysql_error(&error);
                -1
            }
        }
    }

    /// Sends `COM_SET_OPTION` (`0` multi-statements on, `1` off), the toggle mysqli wraps
    /// around `multi_query()` / `query()` like mysqlnd. `1` on success, `-1` with the error
    /// recorded.
    pub fn set_server_option(&mut self, option: i64) -> i64 {
        if !self.ensure_not_busy() {
            return -1;
        }
        match self.conn.set_server_option(option as u16) {
            Ok(()) => 1,
            Err(error) => {
                self.record_mysql_error(&error);
                -1
            }
        }
    }

    /// Sends `COM_DEBUG`, backing `mysqli::dump_debug_info()`. `1` on success, `-1` with the
    /// error recorded (the server requires the SUPER privilege).
    pub fn dump_debug_info(&mut self) -> i64 {
        if !self.ensure_not_busy() {
            return -1;
        }
        match self.conn.dump_debug_info() {
            Ok(()) => {
                self.errcode = 0;
                self.sqlstate = "00000".to_string();
                1
            }
            Err(error) => {
                self.record_mysql_error(&error);
                -1
            }
        }
    }

    /// Returns the info string of the last OK packet ("Records: 3  Duplicates: 0
    /// Warnings: 0", "Rows matched: …"), backing `mysqli::$info` / `mysqli_info()`.
    /// Empty when the server sent none. While a stream worker owns the client, the
    /// current set's OK-packet info that worker reported.
    pub fn info(&self) -> String {
        match self.conn.0.as_ref() {
            Some(client) => client.info_str().into_owned(),
            None => self
                .active_stream
                .as_ref()
                .map(|active| active.info.clone())
                .unwrap_or_default(),
        }
    }

    /// Records a client error from the `mysql` crate as the connection's last error; a
    /// transport error also marks the session lost.
    fn record_mysql_error(&mut self, error: &mysql::Error) {
        self.sqlstate = err_sqlstate(error);
        self.errmsg = error.to_string();
        self.errcode = err_code(error);
        if matches!(error, mysql::Error::IoError(_) | mysql::Error::CodecError(_)) {
            self.lost = true;
        }
    }

    /// Sends a real `COM_PING`, backing `mysqli::ping()`. Returns `1` on success
    /// and `-1` (error recorded) when the server is gone or the client is busy.
    pub fn ping(&mut self) -> i64 {
        if !self.ensure_not_busy() {
            return -1;
        }
        match self.conn.ping() {
            Ok(()) => {
                self.errcode = 0;
                self.sqlstate = "00000".to_string();
                1
            }
            Err(error) => {
                self.record_mysql_error(&error);
                -1
            }
        }
    }

    /// Backs `mysqli::set_charset()`: a name mysqlnd's charset table does not know fails with
    /// its 2019 "Invalid character set was provided" without contacting the server; a known
    /// one runs `SET NAMES <name>` and becomes the charset `change_user()` keeps. Returns `1`
    /// on success and `-1` with the error recorded.
    pub fn set_charset(&mut self, name: &str) -> i64 {
        let Some(canonical) = mysqlnd_charset_name(name) else {
            self.sqlstate = "HY000".to_string();
            self.errcode = 2019;
            self.errmsg = "Invalid character set was provided".to_string();
            return -1;
        };
        if self.exec(format!("SET NAMES {canonical}").as_bytes()) < 0 {
            return -1;
        }
        self.api_charset = Some(canonical.to_string());
        1
    }

    /// Sends `COM_CHANGE_USER`, backing `mysqli::change_user()`: re-authenticates
    /// the same connection, which resets the session (open transactions rolled back,
    /// temporary tables dropped, session variables and charset reset). Returns `1` on
    /// success and `-1` with the error recorded on failure.
    pub fn change_user(&mut self, user: &str, pass: &str, db_name: Option<&str>) -> i64 {
        if !self.ensure_not_busy() {
            return -1;
        }
        let opts = mysql::ChangeUserOpts::default()
            .with_user(Some(user.to_string()))
            .with_pass(Some(pass.to_string()))
            .with_db_name(db_name.map(str::to_string));
        let collation = self.api_charset.as_deref().and_then(mysqlnd_charset_collation);
        let result = match collation {
            Some(collation) => self.conn.change_user_with_collation(opts, collation),
            None => self.conn.change_user(opts),
        };
        match result {
            Ok(()) => {
                self.errcode = 0;
                self.sqlstate = "00000".to_string();
                self.in_transaction = false;
                self.autocommit = true;
                self.current_charset =
                    self.api_charset.clone().unwrap_or_else(|| "utf8mb4".to_string());
                1
            }
            Err(error) => {
                self.record_mysql_error(&error);
                -1
            }
        }
    }

    /// Prepares a statement: translates placeholders and prepares it server-side
    /// for column metadata. Returns the statement or an error message. Rejects a
    /// SQL text that mixes a positional `?` with a named `:name` placeholder
    /// with `HY093` before ever asking the server to prepare it — PDO forbids
    /// combining the two styles in one statement, and MySQL's own placeholder
    /// syntax (a bare `?`) has no way to catch this itself.
    ///
    /// F-MY-03: the placeholder scan is handed this connection's LIVE
    /// `NO_BACKSLASH_ESCAPES` `sql_mode` (the same session state
    /// [`MyConn::no_backslash_escape`] reports to `PDO::quote()`), because that
    /// mode changes where the SERVER thinks a `'…'`/`"…"` literal ends — and a
    /// scanner that disagrees with the server about that disagrees with it about
    /// how many placeholders the statement has. This is the only place the flag can
    /// be read: `translate_placeholders` is a free function with no connection.
    pub fn prepare(&mut self, sql: &[u8], emulated: bool) -> Result<MyStmt, String> {
        self.prepare_inner(sql, emulated, false)
    }

    /// Builds a text statement that sends `sql` exactly as written, without PDO placeholder
    /// parsing: mysqli's `query()` / `real_query()` / `multi_query()` and an async reap, where
    /// `?` and `:name` reach the server untouched (and a misuse is the server's syntax error).
    pub fn prepare_text(&mut self, sql: &[u8]) -> Result<MyStmt, String> {
        self.prepare_inner(sql, true, true)
    }

    /// Shared body of [`MyConn::prepare`] and [`MyConn::prepare_text`]; `raw` skips the
    /// placeholder translation and implies the emulated (text-protocol) path.
    fn prepare_inner(&mut self, sql: &[u8], emulated: bool, raw: bool) -> Result<MyStmt, String> {
        if !self.ensure_not_busy() {
            return Err(self.errmsg.clone());
        }
        let no_backslash_escape = self.no_backslash_escape();
        // ASCII keyword probes and diagnostics read the text lossily; the statement
        // itself is only ever handled as bytes.
        let text = lossy(sql);
        let sql_bytes = sql;
        let sql = &*text;
        if !self.multi_statements && sql_has_multiple_statements(sql_bytes, no_backslash_escape, self.charset()) {
            self.sqlstate = "42000".to_string();
            self.errcode = 1064;
            self.errmsg = "Multiple statements are disabled for this connection".to_string();
            return Err(self.errmsg.clone());
        }
        let (translated, named_map, order, mixed) = if raw {
            (sql_bytes.to_vec(), HashMap::new(), Vec::new(), false)
        } else {
            translate_placeholders_bytes(sql_bytes, no_backslash_escape, true)
        };
        if mixed {
            // Nonzero native code like every other error path here, and `1`
            // specifically to match pg's identical HY093 branch (`pg.rs`,
            // `PgConn::prepare`): the same logical error must not report
            // `errorInfo()[1] == 0` on MySQL and `1` on PostgreSQL.
            self.errcode = 1;
            self.sqlstate = "HY093".to_string();
            self.errmsg =
                "Invalid parameter number: mixed named and positional parameters".to_string();
            return Err(self.errmsg.clone());
        }
        let n_binds = order.iter().copied().max().unwrap_or(0) as usize;
        if emulated {
            self.errcode = 0;
            self.sqlstate = "00000".to_string();
            return Ok(MyStmt {
                conn_id: 0,
                query_string: sql.to_string(),
                statement: None,
                emulated_sql: Some(translated),
                sent_sql: String::new(),
                named_map,
                order,
                binds: vec![Bind::Null; n_binds],
                bound: vec![false; n_binds],
                col_names: Vec::new(),
                col_kinds: Vec::new(),
                col_types: Vec::new(),
                col_tables: Vec::new(),
                col_flags: Vec::new(),
                col_lengths: Vec::new(),
                col_precisions: Vec::new(),
                rows: Vec::new(),
                remaining_rowsets: Vec::new(),
                trailing_error: None,
                pending_row_error: None,
                raw_text: raw,
                cursor: -1,
                executed: false,
                is_call: sql_is_call_statement(sql),
                // A stored mysqli query() buffers only the CURRENT set, like mysqlnd's
                // store_result(): later sets stay on the server until next_result(). With
                // multi-statements off only a CALL (or an EXECUTE of one) returns several sets,
                // so such a raw statement streams (the prelude buffers its first set) and
                // everything else is read at once.
                buffered: self.buffered_query && !(raw && sql_may_return_several_sets(sql)),
                stream_id: None,
                lazy_sets: self.lazy_rowsets,
                cursor_type: 0,
                server_cursor: None,
            });
        }
        match self.conn.prep_bytes(&translated) {
            Ok(statement) => {
                let col_names = statement
                    .columns()
                    .iter()
                    .map(|column| column_display_name(column, self.fetch_table_names))
                    .collect();
                let col_kinds = statement
                    .columns()
                    .iter()
                    .map(ColKind::from_column)
                    .collect();
                // F-MY-08: the raw wire type, kept beside the coarser `ColKind` so
                // `getColumnMeta`'s `native_type` can report MySQL's own type name.
                let col_types = statement
                    .columns()
                    .iter()
                    .map(|c| c.column_type())
                    .collect();
                let col_tables = statement
                    .columns()
                    .iter()
                    .map(|column| column.table_str().into_owned())
                    .collect();
                let col_flags = statement
                    .columns()
                    .iter()
                    .map(Column::flags)
                    .collect();
                let col_lengths = statement
                    .columns()
                    .iter()
                    .map(Column::column_length)
                    .collect();
                let col_precisions = statement
                    .columns()
                    .iter()
                    .map(Column::decimals)
                    .collect();
                // Distinct slots run 1..=N contiguously, so the highest slot in
                // `order` is the bound-value count.
                self.errcode = 0;
                self.sqlstate = "00000".to_string();
                Ok(MyStmt {
                    conn_id: 0,
                    query_string: sql.to_string(),
                    statement: Some(statement),
                    emulated_sql: None,
                    sent_sql: String::new(),
                    named_map,
                    order,
                    binds: vec![Bind::Null; n_binds],
                    bound: vec![false; n_binds],
                    col_names,
                    col_kinds,
                    col_types,
                    col_tables,
                    col_flags,
                    col_lengths,
                    col_precisions,
                    rows: Vec::new(),
                    remaining_rowsets: Vec::new(),
                    trailing_error: None,
                    pending_row_error: None,
                    raw_text: false,
                    cursor: -1,
                    executed: false,
                    is_call: sql_is_call_statement(sql),
                    buffered: self.buffered_query,
                    stream_id: None,
                    lazy_sets: self.lazy_rowsets,
                    cursor_type: 0,
                    server_cursor: None,
                })
            }
            Err(e) => {
                self.record_mysql_error(&e);
                Err(e.to_string())
            }
        }
    }
}

/// Derives MySQL's transaction state after one successful command. Explicit
/// control statements win; DDL implicitly commits; with autocommit disabled a
/// regular statement starts the session transaction.
pub(crate) fn transaction_state_after_sql(
    sql: &str,
    current: bool,
    autocommit: bool,
) -> bool {
    let normalized = sql.trim_start().to_ascii_uppercase();
    if normalized.starts_with("BEGIN") || normalized.starts_with("START TRANSACTION") {
        return true;
    }
    if normalized.starts_with("COMMIT") || normalized.starts_with("END") {
        return normalized.contains("AND CHAIN");
    }
    if normalized.starts_with("ROLLBACK") {
        if normalized.starts_with("ROLLBACK TO") {
            return current;
        }
        return normalized.contains("AND CHAIN");
    }
    if ["ALTER", "CREATE", "DROP", "GRANT", "LOCK", "RENAME", "REVOKE", "TRUNCATE", "UNLOCK"]
        .iter()
        .any(|keyword| normalized.starts_with(keyword))
    {
        return false;
    }
    if autocommit { current } else { true }
}

/// Renders a MySQL `DATE`/`DATETIME`/`TIMESTAMP` value as its canonical text:
/// date-only columns drop the time, others keep `H:M:S` (with a fractional part
/// only when present), matching the server's string output.
fn format_date(kind: ColKind, y: u16, mo: u8, d: u8, h: u8, mi: u8, s: u8, us: u32) -> String {
    if let ColKind::Date = kind {
        return format!("{:04}-{:02}-{:02}", y, mo, d);
    }
    let base = format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, mo, d, h, mi, s);
    if us > 0 {
        format!("{}.{:06}", base, us)
    } else {
        base
    }
}

/// Renders a MySQL `TIME` value as `[-]HH:MM:SS[.ffffff]`, where the hour field
/// rolls in any whole days (`TIME` spans beyond 24h), matching the server's text.
fn format_time(neg: bool, days: u32, h: u8, mi: u8, s: u8, us: u32) -> String {
    let hours = days * 24 + h as u32;
    let sign = if neg { "-" } else { "" };
    let base = format!("{}{:02}:{:02}:{:02}", sign, hours, mi, s);
    if us > 0 {
        format!("{}.{:06}", base, us)
    } else {
        base
    }
}

/// Decodes one `mysql::Value` (with its column kind, for temporal rendering) into
/// a PHP-friendly `Cell` scalar.
fn decode_value(v: Value, kind: ColKind) -> Cell {
    match v {
        Value::NULL => Cell::Null,
        Value::Int(i) => Cell::Int(i),
        // BIGINT UNSIGNED (P2-2): a value above `i64::MAX` would wrap negative
        // through a plain `as i64` cast, silently corrupting the column. PHP's
        // pdo_mysql/mysqlnd matches this numeric-string fallback for any integer
        // too large for a native `zend_long`.
        Value::UInt(u) => {
            if u > i64::MAX as u64 {
                Cell::Text(u.to_string())
            } else {
                Cell::Int(u as i64)
            }
        }
        Value::Float(f) => Cell::Float(f as f64),
        Value::Double(d) => Cell::Float(d),
        // Text, VARCHAR, DECIMAL, BLOB, etc. all arrive as raw bytes.
        Value::Bytes(b) => {
            if matches!(kind, ColKind::Binary) {
                Cell::Bytes(b)
            } else {
                Cell::Text(String::from_utf8_lossy(&b).into_owned())
            }
        }
        Value::Date(y, mo, d, h, mi, s, us) => {
            Cell::Text(format_date(kind, y, mo, d, h, mi, s, us))
        }
        Value::Time(neg, days, h, mi, s, us) => Cell::Text(format_time(neg, days, h, mi, s, us)),
    }
}

/// Decodes a whole result row's values into `Cell`s, pairing each with its
/// column's kind for temporal text rendering.
fn decode_row(values: Vec<Value>, kinds: &[ColKind]) -> Vec<Cell> {
    values
        .into_iter()
        .enumerate()
        .map(|(i, v)| decode_value(v, kinds.get(i).copied().unwrap_or(ColKind::Other)))
        .collect()
}

/// Builds an empty rowset carrying the current MySQL protocol set's metadata.
fn mysql_stream_rowset(
    columns: &[Column],
    affected: i64,
    last_id: Option<u64>,
    fetch_table_names: bool,
) -> MyRowset {
    MyRowset {
        affected,
        last_id,
        col_names: columns
            .iter()
            .map(|column| column_display_name(column, fetch_table_names))
            .collect(),
        col_kinds: columns.iter().map(ColKind::from_column).collect(),
        col_types: columns.iter().map(Column::column_type).collect(),
        col_tables: columns
            .iter()
            .map(|column| column.table_str().into_owned())
            .collect(),
        col_flags: columns.iter().map(Column::flags).collect(),
        col_lengths: columns.iter().map(Column::column_length).collect(),
        col_precisions: columns.iter().map(Column::decimals).collect(),
        rows: Vec::new(),
        row_error: None,
    }
}

/// Drives an already-started MySQL query one row per `Next` command, preserving
/// protocol result-set boundaries for `PDOStatement::nextRowset()`.
fn drive_mysql_stream<T: mysql::prelude::Protocol>(
    result: QueryResult<'_, '_, '_, T>,
    fetch_table_names: bool,
    counters: &mysql::IoCounters,
    commands: &mpsc::Receiver<MyStreamCommand>,
    responses: &mpsc::Sender<MyStreamResponse>,
) -> Result<(), mysql::Error> {
    drive_mysql_stream_signalled(result, fetch_table_names, counters, commands, responses, None)
}

/// [`drive_mysql_stream`], signalling `ready` (an async query's readiness) once the first
/// set's metadata has been sent.
fn drive_mysql_stream_signalled<T: mysql::prelude::Protocol>(
    mut result: QueryResult<'_, '_, '_, T>,
    fetch_table_names: bool,
    counters: &mysql::IoCounters,
    commands: &mpsc::Receiver<MyStreamCommand>,
    responses: &mpsc::Sender<MyStreamResponse>,
    ready: Option<&AsyncReady>,
) -> Result<(), mysql::Error> {
    while let Some(mut set) = result.iter() {
        // A later statement of the batch failed: report its error now (mysqlnd's
        // next_result() fails with it) instead of announcing an empty successful set.
        if set.is_errored() {
            if let Some(Err(error)) = set.next() {
                return Err(error);
            }
        }
        let columns = set.columns();
        let columns: &[Column] = columns.as_ref();
        let kinds = columns.iter().map(ColKind::from_column).collect::<Vec<_>>();
        let rowset = mysql_stream_rowset(
            columns,
            set.affected_rows() as i64,
            set.last_insert_id(),
            fetch_table_names,
        );
        // The last packet read carries the set's status flags: a column-less set's OK packet
        // (its info too), or a row set's metadata EOF (the client never negotiates
        // CLIENT_DEPRECATE_EOF). mysqlnd's more_results() reads that status at once, before
        // the set is consumed; its next_result() still waits for the set's own end.
        let more = Some(counters.last_status() & 0x0008 != 0);
        let info = if columns.is_empty() {
            set.info_str().into_owned()
        } else {
            String::new()
        };
        if responses.send(MyStreamResponse::Rowset(rowset, more, info)).is_err() {
            return Ok(());
        }
        if let Some(ready) = ready {
            signal_ready(ready);
        }
        let mut ended = false;
        while let Ok(command) = commands.recv() {
            match command {
                MyStreamCommand::Next if ended => {
                    let more = counters.last_status() & 0x0008 != 0;
                    if responses.send(MyStreamResponse::RowsetEnd(more)).is_err() {
                        return Ok(());
                    }
                }
                MyStreamCommand::Next => match set.next() {
                    Some(row) => {
                        let decoded = decode_row(row?.unwrap(), &kinds);
                        if responses.send(MyStreamResponse::Row(decoded)).is_err() {
                            return Ok(());
                        }
                    }
                    None => {
                        ended = true;
                        // SERVER_MORE_RESULTS_EXISTS of the set's closing EOF / OK.
                        let more = counters.last_status() & 0x0008 != 0;
                        if responses.send(MyStreamResponse::RowsetEnd(more)).is_err() {
                            return Ok(());
                        }
                    }
                },
                MyStreamCommand::NextSet => {
                    // Skip whatever rows are left, then read the next set.
                    if !ended {
                        for row in set.by_ref() {
                            row?;
                        }
                    }
                    break;
                }
                MyStreamCommand::Close => return Ok(()),
            }
        }
    }
    Ok(())
}

/// Runs a prepared MySQL query on an owned client and returns that client when
/// demand-driven iteration finishes.
fn run_mysql_native_stream(
    mut conn: Conn,
    statement: Statement,
    values: Vec<Value>,
    fetch_table_names: bool,
    commands: mpsc::Receiver<MyStreamCommand>,
    responses: mpsc::Sender<MyStreamResponse>,
) {
    let counters = conn.io_counters();
    let result = match conn.exec_iter(&statement, values) {
        Ok(result) => drive_mysql_stream(result, fetch_table_names, &counters, &commands, &responses),
        Err(error) => Err(error),
    };
    finish_mysql_stream_worker(conn, result, &responses);
}

/// Runs an emulated/text-protocol MySQL query on an owned client.
fn run_mysql_text_stream(
    mut conn: Conn,
    sql: Vec<u8>,
    fetch_table_names: bool,
    commands: mpsc::Receiver<MyStreamCommand>,
    responses: mpsc::Sender<MyStreamResponse>,
) {
    let counters = conn.io_counters();
    let result = match conn.query_iter_bytes(&sql) {
        Ok(result) => drive_mysql_stream(result, fetch_table_names, &counters, &commands, &responses),
        Err(error) => Err(error),
    };
    finish_mysql_stream_worker(conn, result, &responses);
}

/// Reads a MYSQLI_ASYNC query's response on its own worker (`MyConn::async_send` already
/// wrote the command): like [`run_mysql_text_stream`], and `ready` is signalled once the
/// first set's metadata (or the query's outcome) has been sent, which is when mysqlnd's poll
/// sees the link readable.
fn run_mysql_async_text_stream(
    mut conn: Conn,
    fetch_table_names: bool,
    commands: mpsc::Receiver<MyStreamCommand>,
    responses: mpsc::Sender<MyStreamResponse>,
    ready: AsyncReady,
) {
    let counters = conn.io_counters();
    // The query was already written by `MyConn::async_send`.
    let result = match conn.read_query_result() {
        Ok(result) => drive_mysql_stream_signalled(
            result,
            fetch_table_names,
            &counters,
            &commands,
            &responses,
            Some(&ready),
        ),
        Err(error) => Err(error),
    };
    finish_mysql_stream_worker(conn, result, &responses);
    signal_ready(&ready);
}

/// Sends a worker's recovered connection plus final warning/error state.
fn finish_mysql_stream_worker(
    conn: Conn,
    result: Result<(), mysql::Error>,
    responses: &mpsc::Sender<MyStreamResponse>,
) {
    match result {
        Ok(()) => {
            let warnings = conn.warnings();
            let _ = responses.send(MyStreamResponse::Finished(conn, warnings));
        }
        Err(error) => {
            let _ = responses.send(MyStreamResponse::Failed(conn, error));
        }
    }
}

impl MyStmt {
    /// Returns the number of parameter markers in the prepared statement — the
    /// distinct bind slots, matching the server's `param_count` (and mysqli's
    /// `mysqli_stmt::$param_count`), so no client-side `?`-scanning is needed.
    pub fn param_count(&self) -> i64 {
        self.binds.len() as i64
    }

    /// Returns the server-side statement id of a native prepare (mysqli's
    /// `mysqli_stmt::$id`), or `0` for an emulated (client-side) statement.
    pub fn server_statement_id(&self) -> i64 {
        self.statement
            .as_ref()
            .map(|statement| i64::from(statement.id()))
            .unwrap_or(0)
    }

    /// Resolves a named placeholder to its 1-based slot (0 if unknown). The
    /// leading colon is optional.
    pub fn bind_parameter_index(&self, name: &str) -> i64 {
        let bare = name.strip_prefix(':').unwrap_or(name);
        self.named_map.get(bare).copied().unwrap_or(0)
    }

    /// Stores a bound value at the 1-based slot `idx`. Returns `1`/`0`.
    pub fn bind(&mut self, idx: i64, value: Bind) -> i64 {
        if idx < 1 || (idx as usize) > self.binds.len() {
            return 0;
        }
        self.binds[(idx - 1) as usize] = value;
        self.bound[(idx - 1) as usize] = true;
        1
    }

    /// Releases the server-side statement when the connection keeps no statement cache
    /// (mysqli), sending COM_STMT_CLOSE like mysqlnd's mysqli_stmt_close().
    pub fn close_native(&mut self, conn: &mut MyConn) {
        if !conn.closes_statements || conn.conn.0.is_none() {
            return;
        }
        if let Some(statement) = self.statement.take() {
            let _ = conn.conn.close(statement);
        }
    }

    /// Resets the cursor and execution state, keeping the bound values.
    pub fn reset(&mut self, conn: &mut MyConn) -> i64 {
        if let Some(stream_id) = self.stream_id {
            conn.finish_stream(stream_id);
        }
        // An open server cursor needs no wire traffic here: the server closes it on the
        // statement's next execution or close.
        self.server_cursor = None;
        self.cursor = -1;
        self.executed = false;
        self.rows.clear();
        self.remaining_rowsets.clear();
        self.trailing_error = None;
        self.stream_id = None;
        1
    }

    /// mysqli_stmt::send_long_data(): sends one `COM_STMT_SEND_LONG_DATA` chunk of parameter
    /// `index` (0-based) right away, like mysqlnd; the connection remembers it so the next
    /// execution leaves that value out. `1` when sent, `0` without traffic when the link is not
    /// ready (an unbuffered or async result owns the client, or the statement is not native),
    /// `-1` with the connection's error recorded when the command fails.
    pub fn send_long_data(&mut self, conn: &mut MyConn, index: i64, data: &[u8]) -> i64 {
        let Some(statement) = self.statement.as_ref() else {
            return 0;
        };
        let Ok(index) = u16::try_from(index) else {
            return 0;
        };
        if conn.unbuffered_active || conn.conn.0.is_none() {
            return 0;
        }
        match conn.conn.stmt_send_long_data(statement.id(), index, data) {
            Ok(()) => 1,
            Err(error) => {
                conn.record_mysql_error(&error);
                -1
            }
        }
    }

    /// mysqli_stmt::reset(): the local [`MyStmt::reset`] (which finishes this statement's own
    /// unread stream), then `COM_STMT_RESET` for a native statement. `1` on success, `-1`
    /// with the connection's error recorded when the command fails (a lost connection).
    pub fn server_reset(&mut self, conn: &mut MyConn) -> i64 {
        self.reset(conn);
        let Some(statement) = self.statement.as_ref() else {
            return 1;
        };
        if !conn.ensure_not_busy() {
            return -1;
        }
        match conn.conn.stmt_reset(statement.id()) {
            Ok(()) => {
                conn.errcode = 0;
                conn.sqlstate = "00000".to_string();
                conn.errmsg.clear();
                1
            }
            Err(error) => {
                conn.record_mysql_error(&error);
                -1
            }
        }
    }

    /// Makes one materialized result set active and updates connection-level
    /// row-count/insert-id state to match it.
    fn install_rowset(&mut self, conn: &mut MyConn, rowset: MyRowset) {
        conn.changes = if !self.buffered && !rowset.col_names.is_empty() {
            0
        } else {
            rowset.row_count()
        };
        conn.note_last_id(rowset.last_id);
        self.col_names = rowset.col_names;
        self.col_kinds = rowset.col_kinds;
        self.col_types = rowset.col_types;
        self.col_tables = rowset.col_tables;
        self.col_flags = rowset.col_flags;
        self.col_lengths = rowset.col_lengths;
        self.col_precisions = rowset.col_precisions;
        self.rows = rowset.rows;
        self.pending_row_error = rowset.row_error;
        self.cursor = -1;
        self.executed = true;
        conn.unbuffered_active = !self.buffered
            && (self.stream_id.is_some() || !self.rows.is_empty());
    }

    /// Advances to the next MySQL result set, discarding unread streamed rows as
    /// mysqlnd does. Returns `1` when a rowset became active and `0` at protocol EOF.
    pub fn next_rowset(&mut self, conn: &mut MyConn) -> i64 {
        if let Some(stream_id) = self.stream_id {
            if self.remaining_rowsets.is_empty() {
                loop {
                    match conn.next_stream_row(stream_id) {
                        Ok(Some(_)) => {}
                        Ok(None) => break,
                        Err(code) => return code,
                    }
                }
                match conn.next_stream_rowset(stream_id) {
                    Ok(Some(rowset)) => self.remaining_rowsets.push(rowset),
                    Ok(None) => self.stream_id = None,
                    Err(code) => return code,
                }
            }
            self.rows.clear();
            self.cursor = -1;
        }
        if self.remaining_rowsets.is_empty() {
            if self.stream_id.is_none() {
                conn.unbuffered_active = false;
            }
            if let Some(error) = self.trailing_error.take() {
                conn.record_mysql_error(&error);
                return -1;
            }
            return 0;
        }
        let rowset = self.remaining_rowsets.remove(0);
        self.install_rowset(conn, rowset);
        1
    }

    /// Clears all bound values back to NULL.
    pub fn clear_bindings(&mut self) -> i64 {
        for (b, bound) in self.binds.iter_mut().zip(self.bound.iter_mut()) {
            *b = Bind::Null;
            *bound = false;
        }
        1
    }

    /// Builds the positional `mysql::Value` list (one per `?`, following `order`)
    /// for the prepared execution.
    fn build_values(&self) -> Vec<Value> {
        self.order
            .iter()
            .map(|&slot| match &self.binds[(slot - 1) as usize] {
                Bind::Null => Value::NULL,
                Bind::Int(v) => Value::Int(*v),
                Bind::Float(v) => Value::Double(*v),
                Bind::Text(s) | Bind::NationalText(s) => Value::Bytes(s.clone()),
                Bind::Bytes(b) => Value::Bytes(b.clone()),
            })
            .collect()
    }

    /// Builds one flag per emitted positional marker, marking text binds
    /// (`Text`/`NationalText`) whose exact bytes must reach the server quoted, even
    /// when they are not valid UTF-8 (a gbk or sjis string on a matching connection).
    fn build_text_flags(&self) -> Vec<bool> {
        self.order
            .iter()
            .map(|&slot| {
                matches!(
                    &self.binds[(slot - 1) as usize],
                    Bind::Text(_) | Bind::NationalText(_)
                )
            })
            .collect()
    }

    /// Builds one flag per emitted positional marker, identifying national-text
    /// values for MySQL's emulated `N'…'` literal syntax.
    fn build_national_flags(&self) -> Vec<bool> {
        self.order
            .iter()
            .map(|&slot| matches!(&self.binds[(slot - 1) as usize], Bind::NationalText(_)))
            .collect()
    }

    /// Executes the query once, either buffering decoded rows or starting the
    /// demand worker. Records row count and last insert id on the connection.
    ///
    /// P0-C: row materialization is decided from the EXECUTED result's live
    /// column metadata (`res.columns()`), not from `self.col_kinds` captured at
    /// PREPARE time. MySQL's `COM_STMT_PREPARE` reports zero columns for a
    /// `CALL proc()` statement — the result shape is only known once the
    /// procedure actually runs — so gating on the prepare-time count made
    /// `is_select` false for every `CALL`, silently dropping the procedure's
    /// rows off the wire. `res.columns()` must be read here, before the drain
    /// loop below: the crate's `QueryResult` is a state machine, and once the
    /// current result set's rows are fully consumed its `columns()` reports
    /// none, so metadata has to be captured while still on the just-executed
    /// set. When the live result has columns, `self.col_names`/`self.col_kinds`
    /// are refreshed from it too, so `columnCount()`/`getColumnMeta()` reflect
    /// the procedure's real output columns rather than the empty prepare-time
    /// set. A genuine non-SELECT (e.g. an `INSERT` via a prepared statement)
    /// still reports zero live columns, so it keeps taking the
    /// `affected_rows()` path below unchanged.
    ///
    /// This alone is not sufficient, though: the generated `PDOStatement::
    /// execute()` prelude reads `column_count()` BEFORE ever calling `step()`
    /// (and thus before this method has run even once) to decide whether the
    /// upcoming first `step()` is a throwaway "run the DML" call or a real
    /// "pre-fetch the first row" call whose result must be cached. A `CALL`'s
    /// prepare-time column count is genuinely `0` at that point (this method
    /// has not run yet to refresh it), so without `column_count()`'s own
    /// `is_call` placeholder (see its doc comment), the prelude picks the
    /// throwaway branch and discards this method's very first materialized row.
    fn execute(&mut self, conn: &mut MyConn) -> Result<(), i64> {
        // Every MySQL execution, PDO's and mysqli's (query(), real_query(), multi_query(),
        // a prepared execute()), passes here exactly once: count it, with its SQL, for the
        // exact profiler (an async query counts at its send instead).
        crate::instr_io::note();
        if crate::instr_io::query_active() {
            crate::instr_io::note_query(&self.query_string);
        }
        if self.emulated_sql.is_some() {
            return self.execute_emulated(conn);
        }
        let values = self.build_values();
        let statement = self
            .statement
            .as_ref()
            .expect("native MySQL statement missing its prepared handle")
            .clone();
        self.server_cursor = None;
        if !self.buffered && self.cursor_type != 0 {
            return self.execute_with_cursor(conn, statement, values);
        }
        if !self.buffered {
            let (stream_id, rowset) = conn.start_native_stream(statement, values)?;
            self.stream_id = Some(stream_id);
            self.remaining_rowsets.clear();
            self.trailing_error = None;
            self.install_rowset(conn, rowset);
            conn.note_transaction_sql(&self.query_string);
            return Ok(());
        }
        let outcome: Result<Vec<MyRowset>, mysql::Error> = (|| {
            let mut res = conn.conn.exec_iter(&statement, values)?;
            let mut rowsets = Vec::new();
            while let Some(mut set) = res.iter() {
                let last_id = set.last_insert_id();
                let affected = set.affected_rows() as i64;
                let live = set.columns();
                let cols: &[Column] = live.as_ref();
                let col_names = cols
                    .iter()
                    .map(|column| column_display_name(column, conn.fetch_table_names))
                    .collect::<Vec<_>>();
                let col_kinds = cols.iter().map(ColKind::from_column).collect::<Vec<_>>();
                let col_types = cols
                    .iter()
                    .map(|column| column.column_type())
                    .collect::<Vec<_>>();
                let col_tables = cols
                    .iter()
                    .map(|column| column.table_str().into_owned())
                    .collect::<Vec<_>>();
                let col_flags = cols.iter().map(Column::flags).collect::<Vec<_>>();
                let col_lengths = cols.iter().map(Column::column_length).collect::<Vec<_>>();
                let col_precisions = cols.iter().map(Column::decimals).collect::<Vec<_>>();
                let mut rows = Vec::new();
                for row in set.by_ref() {
                    rows.push(decode_row(row?.unwrap(), &col_kinds));
                }
                rowsets.push(MyRowset {
                    affected,
                    last_id,
                    col_names,
                    col_kinds,
                    col_types,
                    col_tables,
                    col_flags,
                    col_lengths,
                    col_precisions,
                    rows,
                    row_error: None,
                });
            }
            Ok(rowsets)
        })();
        let warnings = conn.conn.warnings();
        match outcome {
            Ok(mut rowsets) => {
                conn.errcode = 0;
                conn.sqlstate = "00000".to_string();
                conn.warning_count = warnings;
                let first = if rowsets.is_empty() {
                    MyRowset {
                        affected: 0,
                        last_id: None,
                        col_names: self.col_names.clone(),
                        col_kinds: self.col_kinds.clone(),
                        col_types: self.col_types.clone(),
                        col_tables: self.col_tables.clone(),
                        col_flags: self.col_flags.clone(),
                        col_lengths: self.col_lengths.clone(),
                        col_precisions: self.col_precisions.clone(),
                        rows: Vec::new(),
                        row_error: None,
                    }
                } else {
                    rowsets.remove(0)
                };
                self.remaining_rowsets = rowsets;
                self.install_rowset(conn, first);
                conn.note_transaction_sql(&self.query_string);
                Ok(())
            }
            Err(e) => {
                conn.record_mysql_error(&e);
                Err(-1)
            }
        }
    }

    /// Executes a native statement asking the server for a read-only cursor
    /// (mysqli's `MYSQLI_CURSOR_TYPE_READ_ONLY`). When the server opens one, only the
    /// metadata is read and `step()` fetches the rows one `COM_STMT_FETCH` at a time; a
    /// statement the server runs without a cursor (no result set, or a `CALL`) is
    /// materialized like a buffered execution, keeping a later set's error for
    /// `next_result()`.
    fn execute_with_cursor(
        &mut self,
        conn: &mut MyConn,
        statement: Statement,
        values: Vec<Value>,
    ) -> Result<(), i64> {
        let fetch_table_names = conn.fetch_table_names;
        let cursor_type = self.cursor_type;
        type CursorOutcome = (Vec<MyRowset>, Option<Arc<[Column]>>, Option<mysql::Error>);
        let outcome: Result<CursorOutcome, mysql::Error> = (|| {
            let mut res = conn.conn.exec_iter_with_cursor(
                &statement,
                mysql::Params::Positional(values),
                cursor_type,
            )?;
            let mut rowsets = Vec::new();
            let mut first_columns = None;
            // Without a granted cursor (a CALL) every set is buffered here, but like
            // collect_text_rowsets_until_error a later statement's failure keeps the sets
            // before it: execute() succeeds and next_result() reports that error (mysqlnd
            // reads further sets only on demand). A failing first set fails execute().
            while let Some(mut set) = res.iter() {
                if set.is_errored() {
                    if let Some(Err(error)) = set.next() {
                        if rowsets.is_empty() {
                            return Err(error);
                        }
                        return Ok((rowsets, first_columns, Some(error)));
                    }
                }
                let live = set.columns();
                let cols: &[Column] = live.as_ref();
                if first_columns.is_none() && !cols.is_empty() {
                    first_columns = Some(Arc::<[Column]>::from(cols.to_vec()));
                }
                let kinds = cols.iter().map(ColKind::from_column).collect::<Vec<_>>();
                let mut rowset = mysql_stream_rowset(
                    cols,
                    set.affected_rows() as i64,
                    set.last_insert_id(),
                    fetch_table_names,
                );
                let mut ended = false;
                for row in set.by_ref() {
                    match row {
                        Ok(row) => rowset.rows.push(decode_row(row.unwrap(), &kinds)),
                        Err(error) if rowsets.is_empty() => return Err(error),
                        // A later set is still announced and fails when its rows are read.
                        Err(error) => {
                            rowset.row_error = Some(error);
                            ended = true;
                            break;
                        }
                    }
                }
                rowsets.push(rowset);
                if ended {
                    break;
                }
            }
            Ok((rowsets, first_columns, None))
        })();
        let warnings = conn.conn.warnings();
        let cursor_open = conn
            .conn
            .status_flags()
            .contains(mysql::consts::StatusFlags::SERVER_STATUS_CURSOR_EXISTS);
        match outcome {
            Ok((mut rowsets, columns, trailing_error)) => {
                conn.errcode = 0;
                conn.sqlstate = "00000".to_string();
                conn.warning_count = warnings;
                let first = if rowsets.is_empty() {
                    MyRowset::empty()
                } else {
                    rowsets.remove(0)
                };
                self.remaining_rowsets = rowsets;
                self.trailing_error = trailing_error;
                self.install_rowset(conn, first);
                if let (true, Some(columns)) = (cursor_open, columns) {
                    self.server_cursor = Some(MyServerCursor {
                        columns,
                        exhausted: false,
                        drained: false,
                    });
                }
                conn.note_transaction_sql(&self.query_string);
                Ok(())
            }
            Err(e) => {
                conn.record_mysql_error(&e);
                Err(-1)
            }
        }
    }

    /// Advances an open server cursor: the next buffered row after `fetch_all()`, otherwise
    /// one `COM_STMT_FETCH` of a single row (mysqlnd's default prefetch). `1` with the row
    /// active, `0` once the cursor is exhausted, `-1` with the error recorded.
    fn step_server_cursor(&mut self, conn: &mut MyConn) -> i64 {
        let Some(cursor) = self.server_cursor.as_mut() else {
            return 0;
        };
        if cursor.drained || cursor.exhausted {
            self.cursor += 1;
            return if (self.cursor as usize) < self.rows.len() { 1 } else { 0 };
        }
        let stmt_id = self
            .statement
            .as_ref()
            .map(Statement::id)
            .expect("cursor statement missing its prepared handle");
        if conn.client_unavailable() {
            return -1;
        }
        match conn.conn.stmt_fetch(stmt_id, 1, Arc::clone(&cursor.columns)) {
            Ok((rows, _)) => {
                self.rows.clear();
                self.cursor = 0;
                match rows.into_iter().next() {
                    Some(row) => {
                        self.rows.push(decode_row(row.unwrap(), &self.col_kinds));
                        1
                    }
                    None => {
                        cursor.exhausted = true;
                        0
                    }
                }
            }
            Err(e) => {
                conn.record_mysql_error(&e);
                -1
            }
        }
    }

    /// mysqli_stmt::fetch() past an exhausted read-only cursor: mysqlnd sends one more
    /// `COM_STMT_FETCH`, which the server answers with an error (the cursor is closed), and
    /// fails without recording or reporting that error. The command goes on the wire so the
    /// statistics count it; its answer is consumed and dropped. The exhausted set's local
    /// cursor state is already reset, and the error answer carries no row, so the fetch
    /// needs only the prepared statement's id. Always `0`.
    pub fn fetch_past_cursor_end(&mut self, conn: &mut MyConn) -> i64 {
        let Some(statement) = self.statement.as_ref() else {
            return 0;
        };
        if conn.client_unavailable() {
            return 0;
        }
        let no_columns: Arc<[Column]> = Arc::from(Vec::new());
        let _ = conn.conn.stmt_fetch(statement.id(), 1, no_columns);
        0
    }

    /// Reads every remaining row of an open server cursor with one `COM_STMT_FETCH`
    /// (mysqlnd's `get_result()` / `store_result()` on a cursor statement); `step()` then
    /// walks them. Returns the number of rows read, `0` without an open cursor, or `-1`
    /// with the error recorded.
    pub fn cursor_fetch_all(&mut self, conn: &mut MyConn) -> i64 {
        let Some(cursor) = self.server_cursor.as_mut() else {
            return 0;
        };
        if cursor.drained || cursor.exhausted {
            return 0;
        }
        let stmt_id = self
            .statement
            .as_ref()
            .map(Statement::id)
            .expect("cursor statement missing its prepared handle");
        if conn.client_unavailable() {
            return -1;
        }
        match conn.conn.stmt_fetch(stmt_id, u32::MAX, Arc::clone(&cursor.columns)) {
            Ok((rows, _)) => {
                cursor.drained = true;
                self.rows = rows
                    .into_iter()
                    .map(|row| decode_row(row.unwrap(), &self.col_kinds))
                    .collect();
                self.cursor = -1;
                self.rows.len() as i64
            }
            Err(e) => {
                conn.record_mysql_error(&e);
                -1
            }
        }
    }

    /// Sets mysqli's cursor type for the next execution (`0` none, `1` read-only).
    pub fn set_cursor_type(&mut self, cursor_type: i64) {
        self.cursor_type = u8::try_from(cursor_type).unwrap_or(0);
    }

    /// Whether the last execution left an open server cursor (mysqlnd's `cursor_exists`).
    pub fn cursor_open(&self) -> bool {
        self.server_cursor.is_some()
    }

    /// Executes an emulated MySQL statement through the text protocol after
    /// client-side placeholder substitution and materializes its first result.
    fn execute_emulated(&mut self, conn: &mut MyConn) -> Result<(), i64> {
        if self.bound.iter().any(|bound| !bound) {
            conn.sqlstate = "HY093".to_string();
            conn.errcode = 1;
            conn.errmsg = "Invalid parameter number: number of bound variables does not match number of tokens".to_string();
            return Err(-1);
        }
        let emulated_sql = self
            .emulated_sql
            .as_deref()
            .expect("emulated MySQL statement missing SQL");
        let sql: Vec<u8> = if self.raw_text {
            emulated_sql.to_vec()
        } else {
            let values = self.build_values();
            let national = self.build_national_flags();
            let text = self.build_text_flags();
            let live_no_backslash = conn.no_backslash_escape();
            match interpolate_emulated_bytes(
                emulated_sql,
                &values,
                &national,
                &text,
                live_no_backslash,
                conn.charset(),
            ) {
                Ok(sql) => sql,
                Err(message) => {
                    conn.sqlstate = "HY093".to_string();
                    conn.errcode = 1;
                    conn.errmsg = message;
                    return Err(-1);
                }
            }
        };
        self.sent_sql = lossy(&sql).into_owned();
        if !self.buffered {
            let (stream_id, rowset) = conn.start_text_stream(sql)?;
            self.stream_id = Some(stream_id);
            self.remaining_rowsets.clear();
            self.trailing_error = None;
            self.install_rowset(conn, rowset);
            conn.note_transaction_sql(&self.query_string);
            return Ok(());
        }
        let fetch_table_names = conn.fetch_table_names;
        // A later statement's failure (a `CALL` whose procedure fails after a first set) is
        // kept for next_rowset(), like mysqlnd, which reads further sets only on demand.
        let (rowsets, trailing_error) =
            collect_text_rowsets_until_error(&mut conn.conn, sql, fetch_table_names);
        let outcome = match trailing_error {
            Some(error) if rowsets.is_empty() => Err(error),
            trailing_error => {
                self.trailing_error = trailing_error;
                Ok(rowsets)
            }
        };
        let warnings = conn.conn.warnings();
        match outcome {
            Ok(mut rowsets) => {
                conn.errcode = 0;
                conn.sqlstate = "00000".to_string();
                conn.warning_count = warnings;
                let first = if rowsets.is_empty() {
                    MyRowset {
                        affected: 0,
                        last_id: None,
                        col_names: Vec::new(),
                        col_kinds: Vec::new(),
                        col_types: Vec::new(),
                        col_tables: Vec::new(),
                        col_flags: Vec::new(),
                        col_lengths: Vec::new(),
                        col_precisions: Vec::new(),
                        rows: Vec::new(),
                        row_error: None,
                    }
                } else {
                    rowsets.remove(0)
                };
                self.remaining_rowsets = rowsets;
                self.install_rowset(conn, first);
                conn.note_transaction_sql(&self.query_string);
                Ok(())
            }
            Err(error) => {
                conn.record_mysql_error(&error);
                Err(-1)
            }
        }
    }

    /// Whether the current result set is followed by another one, without reading it:
    /// a streaming set's closing EOF/OK flag, or a buffered statement's remaining sets.
    pub fn more_results(&self, conn: &MyConn) -> bool {
        match self.stream_id {
            Some(stream_id) => conn.stream_more_sets(stream_id),
            None => !self.remaining_rowsets.is_empty() || self.trailing_error.is_some(),
        }
    }

    /// Executes the statement without reading a row: mysqli_stmt::execute(), which leaves
    /// a result set's rows on the server until they are stored or fetched (mysqlnd). `0` on
    /// success, the negative error code `step()` would return otherwise.
    pub fn execute_only(&mut self, conn: &mut MyConn) -> i64 {
        if !self.executed {
            if let Err(code) = self.execute(conn) {
                return code;
            }
        }
        0
    }

    /// Advances to the next row: `1` for a row, `0` when exhausted, `-1` on error.
    /// Executes lazily on the first call.
    pub fn step(&mut self, conn: &mut MyConn) -> i64 {
        if !self.executed {
            if let Err(code) = self.execute(conn) {
                return code;
            }
        }
        if self.server_cursor.is_some() {
            return self.step_server_cursor(conn);
        }
        if let Some(stream_id) = self.stream_id {
            return match conn.next_stream_row(stream_id) {
                Ok(Some(row)) => {
                    self.rows.clear();
                    self.rows.push(row);
                    self.cursor = 0;
                    1
                }
                Ok(None) => {
                    self.rows.clear();
                    self.cursor = 0;
                    if self.lazy_sets {
                        // mysqli advances explicitly (next_result()).
                        return 0;
                    }
                    match conn.next_stream_rowset(stream_id) {
                        Ok(Some(rowset)) => self.remaining_rowsets.push(rowset),
                        Ok(None) => self.stream_id = None,
                        Err(code) => return code,
                    }
                    0
                }
                Err(code) => code,
            };
        }
        self.cursor += 1;
        if (self.cursor as usize) < self.rows.len() {
            1
        } else {
            conn.unbuffered_active = false;
            if let Some(error) = self.pending_row_error.take() {
                conn.record_mysql_error(&error);
                return -1;
            }
            0
        }
    }

    /// Returns the current cell at column `i`, if a row is active.
    fn cell(&self, i: i64) -> Option<&Cell> {
        if self.cursor < 0 {
            return None;
        }
        self.rows
            .get(self.cursor as usize)
            .and_then(|row| row.get(i as usize))
    }

    /// Number of result columns (available before execution).
    ///
    /// P0-C: for an unexecuted `CALL` (`self.is_call`, `self.col_names` still
    /// empty), this reports a placeholder `1` instead of the genuine prepare-time
    /// `0`. The generated `PDOStatement::execute()` prelude reads this count
    /// right before its first `step()` to decide which of two branches to take:
    /// a `0` means "no-result statement" (INSERT/UPDATE/DELETE/DDL) — it runs one
    /// throwaway `step()` and does not cache the result for the caller's first
    /// `fetch()`; a non-zero count means "SELECT-style" — it caches that same
    /// first `step()`'s row so no fetch ever skips it. A `CALL`'s real column
    /// count is not known until it actually runs (`execute()` below refreshes
    /// `col_names`/`col_kinds` from the live result), so reporting the genuine `0`
    /// here would misroute a row-producing `CALL` into the no-result branch,
    /// silently discarding the very first row it returns — the observed bug this
    /// hack fixes. Once executed, `col_names` reflects the real (possibly still
    /// zero, for a `CALL` with no internal `SELECT`) count and this reports it
    /// unconditionally — the placeholder only ever applies pre-execution.
    pub fn column_count(&self) -> i64 {
        if (self.is_call || self.emulated_sql.is_some())
            && !self.executed
            && self.col_names.is_empty()
        {
            1
        } else {
            self.col_names.len() as i64
        }
    }

    /// Name of result column `i` (0-based).
    pub fn column_name(&self, i: i64) -> String {
        self.col_names.get(i as usize).cloned().unwrap_or_default()
    }

    /// MySQL native type name of result column `i` (0-based) — the server's own
    /// name for the column's wire type (`LONG`, `VAR_STRING`, `NEWDECIMAL`, `BIT`,
    /// `JSON`, `TIMESTAMP`, …), exactly as php-src's `type_to_name_native` spells
    /// it (`ext/pdo_mysql/mysql_statement.c:716-770`; see [`native_type_name`]).
    /// Backs `getColumnMeta`'s `native_type` on a `mysql:` statement (F-MY-08),
    /// which until now fell through to the generic SQLite storage-class names
    /// ("integer"/"double"/"string") — the wrong vocabulary for this driver, and
    /// one that cannot distinguish a `VARCHAR` from a `BLOB` from a `DECIMAL`.
    ///
    /// Read from the column descriptor rather than a live cell (mirroring the pg
    /// accessor), so it reports the column's DECLARED type whether or not a row is
    /// active — a NULL value never degrades it to a runtime storage class.
    ///
    /// Empty string for an out-of-range index, and for the wire types php-src
    /// itself has no name for (where it omits the `native_type` key entirely):
    /// `""` is the neutral "no metadata / not this driver" value the bridge's
    /// dispatch already uses.
    pub fn column_native_type(&self, i: i64) -> String {
        if i < 0 {
            return String::new();
        }
        self.col_types
            .get(i as usize)
            .map(|&t| native_type_name(t).to_string())
            .unwrap_or_default()
    }

    /// Returns the server-provided table label for result column `i`.
    pub fn column_table_name(&self, i: i64) -> String {
        if i < 0 {
            return String::new();
        }
        self.col_tables.get(i as usize).cloned().unwrap_or_default()
    }

    /// Returns the raw MySQL `ColumnFlags` bits for result column `i`.
    pub fn column_flags(&self, i: i64) -> i64 {
        if i < 0 {
            return 0;
        }
        self.col_flags
            .get(i as usize)
            .map(|flags| i64::from(flags.bits()))
            .unwrap_or(0)
    }

    /// Returns MySQL's declared maximum column byte length.
    pub fn column_len(&self, i: i64) -> i64 {
        if i < 0 {
            return 0;
        }
        self.col_lengths
            .get(i as usize)
            .map(|length| i64::from(*length))
            .unwrap_or(0)
    }

    /// Returns MySQL's native decimals/precision marker for the column.
    pub fn column_precision(&self, i: i64) -> i64 {
        if i < 0 {
            return 0;
        }
        self.col_precisions
            .get(i as usize)
            .map(|precision| i64::from(*precision))
            .unwrap_or(0)
    }

    /// SQLite-compatible type code for the current row's column `i`:
    /// 1=int, 2=float, 3=text, 4=blob, 5=null.
    pub fn column_type(&self, i: i64) -> i64 {
        match self.cell(i) {
            Some(Cell::Int(_)) => 1,
            Some(Cell::Float(_)) => 2,
            Some(Cell::Text(_)) => 3,
            Some(Cell::Bytes(_)) => 4,
            _ => 5,
        }
    }

    /// Current row's column `i` as an integer.
    pub fn column_int(&self, i: i64) -> i64 {
        match self.cell(i) {
            Some(Cell::Int(v)) => *v,
            Some(Cell::Float(v)) => *v as i64,
            Some(Cell::Text(s)) => s.trim().parse().unwrap_or(0),
            Some(Cell::Bytes(b)) => String::from_utf8_lossy(b).trim().parse().unwrap_or(0),
            _ => 0,
        }
    }

    /// Current row's column `i` as a double.
    pub fn column_double(&self, i: i64) -> f64 {
        match self.cell(i) {
            Some(Cell::Float(v)) => *v,
            Some(Cell::Int(v)) => *v as f64,
            Some(Cell::Text(s)) => s.trim().parse().unwrap_or(0.0),
            Some(Cell::Bytes(b)) => String::from_utf8_lossy(b).trim().parse().unwrap_or(0.0),
            _ => 0.0,
        }
    }

    /// Current row's column `i` as byte-counted PDO data.
    pub fn column_data(&self, i: i64) -> Vec<u8> {
        match self.cell(i) {
            Some(Cell::Bytes(b)) => b.clone(),
            Some(Cell::Text(s)) => s.as_bytes().to_vec(),
            Some(Cell::Int(v)) => v.to_string().into_bytes(),
            Some(Cell::Float(v)) => v.to_string().into_bytes(),
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Generic PDO scanning keeps SQL Server `#temp` identifiers visible and
    /// still rewrites a named marker that follows them.
    #[test]
    fn generic_pdo_placeholders_support_sqlsrv_temp_tables() {
        let (sql, named, order, mixed) = translate_pdo_placeholders(
            "INSERT INTO #elephc_sqlsrv_bridge(label) VALUES (:label)",
        );
        assert_eq!(
            sql,
            "INSERT INTO #elephc_sqlsrv_bridge(label) VALUES (?)"
        );
        assert_eq!(named.get("label"), Some(&1));
        assert_eq!(order, vec![1]);
        assert!(!mixed);
    }

    /// Verifies a colon following a MySQL backslash-escaped quote remains
    /// literal text while the later named placeholder receives the first slot.
    #[test]
    fn mysql_backslash_escaped_quote_does_not_open_placeholder_scanning() {
        let sql = r"SELECT 'it\'s :literal', :bound";
        let (translated, named, order, mixed) = translate_placeholders(sql, false);

        assert_eq!(translated, r"SELECT 'it\'s :literal', ?");
        assert_eq!(named.len(), 1);
        assert_eq!(named.get("bound"), Some(&1));
        assert_eq!(order, vec![1]);
        assert!(!mixed);
    }

    /// Emulated interpolation skips quoted/comment markers and escapes a real
    /// placeholder value through mysql_common's protocol-aware literal renderer.
    #[test]
    fn emulated_interpolation_replaces_only_real_placeholders() {
        let (sql, _, order, mixed) = translate_placeholders(
            "SELECT '?', /* ? */ :first, :name, ??",
            false,
        );
        assert!(!mixed);
        assert_eq!(order, vec![1, 2]);
        let rendered = interpolate_emulated_sql(
            &sql,
            &[Value::Bytes(b"O'Reilly".to_vec()), Value::Int(7)],
            &[false, false],
            false,
            "utf8mb4",
        )
        .expect("emulated SQL renders");
        assert_eq!(rendered, "SELECT '?', /* ? */ 'O\\'Reilly', 7, ??");
    }

    /// A bound string whose last byte is a gbk lead (UTF-8 `é` ends in 0xA9) used to
    /// leave `\'` as `0xA9 0x5C 0x27`, which gbk reads as one character followed by a
    /// bare quote. The charset-aware escape must not let the quote close the literal:
    /// it is covered by the value's own escape under gbk and untouched under utf8mb4.
    #[test]
    fn emulated_interpolation_escapes_by_the_connection_charset() {
        let value = [Value::Bytes("\u{e9}' OR 1=1 -- ".as_bytes().to_vec())];
        let utf8 = interpolate_emulated_sql("SELECT ?", &value, &[false], false, "utf8mb4")
            .expect("utf8mb4 renders");
        assert_eq!(utf8, "SELECT '\u{e9}\\' OR 1=1 -- '");
        let gbk = interpolate_emulated_sql("SELECT ?", &value, &[false], false, "gbk")
            .expect("gbk renders");
        // 0xC3 0xA9 is one complete gbk character, so it is copied whole and the
        // quote after it gets its own backslash: no byte swallows the escape.
        assert_eq!(gbk, "SELECT '\u{e9}\\' OR 1=1 -- '");
    }

    /// A text bind holding gbk bytes that are not valid UTF-8 reaches the server as the
    /// raw, charset-escaped quoted literal (php sends the bytes), not as a hex literal
    /// MariaDB rejects with error 1300; a binary bind with the same bytes keeps the hex.
    #[test]
    fn emulated_interpolation_sends_non_utf8_text_binds_raw() {
        // 0x83 0x5c ... is not UTF-8; under gbk 83 5c is one character, so the quote
        // after it is escaped on its own.
        let value = [Value::Bytes(b"\x83\x5c' OR '1'='1".to_vec())];
        let raw = interpolate_emulated_bytes(b"SELECT ?", &value, &[false], &[true], false, "gbk")
            .expect("text bind renders");
        assert_eq!(raw, b"SELECT '\x83\x5c\\' OR \\'1\\'=\\'1'".to_vec());
        let national =
            interpolate_emulated_bytes(b"SELECT ?", &value, &[true], &[true], false, "gbk")
                .expect("national text bind renders");
        assert_eq!(national, b"SELECT N'\x83\x5c\\' OR \\'1\\'=\\'1'".to_vec());
        let blob = interpolate_emulated_bytes(b"SELECT ?", &value, &[false], &[false], false, "gbk")
            .expect("binary bind renders");
        assert!(blob.starts_with(b"SELECT 0x"), "binary bytes keep the hex literal");
    }

    /// A statement whose own literal holds gbk bytes (not valid UTF-8) is translated
    /// and interpolated byte for byte: no refusal and no re-encoding around the `?`.
    #[test]
    fn non_utf8_statement_text_survives_translation_and_interpolation() {
        let sql: &[u8] = b"SELECT '\x83\x5c', ?, :tail";
        let (translated, named, order, mixed) = translate_placeholders_bytes(sql, false, true);
        assert!(mixed);
        assert_eq!(translated, b"SELECT '\x83\x5c', ?, ?".to_vec());
        assert_eq!((named.len(), order.len()), (1, 2));
        let (translated, _, _, _) = translate_placeholders_bytes(b"SELECT '\x83\x5c\xff', ?", false, true);
        let out = interpolate_emulated_bytes(
            &translated,
            &[Value::Int(5)],
            &[false],
            &[false],
            false,
            "gbk",
        )
        .expect("renders");
        assert_eq!(out, b"SELECT '\x83\x5c\xff', 5".to_vec());
    }

    /// A UTF-8 value whose multi-byte character ends in a gbk lead byte followed by an
    /// escaped quote must never produce an odd backslash run the server could pair
    /// with that lead: the lead is escaped itself (or the value falls back to hex).
    #[test]
    fn emulated_interpolation_never_lets_a_lead_byte_swallow_the_escape() {
        // U+4F60 is E4 BD A0: under gbk E4 BD is a character and A0 is a lone lead.
        let value = [Value::Bytes("\u{4f60}'".as_bytes().to_vec())];
        let rendered = interpolate_emulated_sql("SELECT ?", &value, &[false], false, "gbk")
            .expect("gbk renders");
        assert!(
            rendered == "SELECT '\u{4f60}\\''" || rendered.starts_with("SELECT 0x"),
            "unexpected rendering: {rendered}"
        );
        assert!(!rendered.contains("\u{4f60}'"), "bare quote after the lead: {rendered}");
    }

    /// Under `NO_BACKSLASH_ESCAPES` an emulated string doubles only the quote, and a
    /// backslash stays literal, whatever the charset.
    #[test]
    fn emulated_interpolation_honors_no_backslash_escapes() {
        let value = [Value::Bytes(b"a\\'b".to_vec())];
        let rendered = interpolate_emulated_sql("SELECT ?", &value, &[false], true, "gbk")
            .expect("renders");
        assert_eq!(rendered, "SELECT 'a\\''b'");
    }

    /// Bytes that are not valid UTF-8 cannot travel as the statement text, so they
    /// render as a hex literal: no quote or backslash is left to break out of.
    #[test]
    fn emulated_interpolation_hex_encodes_non_utf8_bytes() {
        let value = [Value::Bytes(vec![0xBF, 0x27, 0x20, 0x4F, 0x52])];
        let rendered = interpolate_emulated_sql("SELECT ?", &value, &[false], false, "gbk")
            .expect("renders");
        assert_eq!(rendered, "SELECT 0xBF27204F52");
    }

    /// National string parameters add the `N` introducer only to the matching
    /// emulated placeholder and leave ordinary strings unchanged.
    #[test]
    fn emulated_interpolation_marks_national_strings() {
        let rendered = interpolate_emulated_sql(
            "SELECT ?, ?",
            &[Value::Bytes(b"national".to_vec()), Value::Bytes(b"plain".to_vec())],
            &[true, false],
            false,
            "utf8mb4",
        )
        .expect("emulated national SQL renders");
        assert_eq!(rendered, "SELECT N'national', 'plain'");
    }

    /// A national string on a gbk connection whose escape splits a UTF-8 character
    /// takes the hex fallback; it must never be the invalid `N0x..`, and a plain
    /// string with the same bytes keeps the bare hex literal.
    #[test]
    fn emulated_interpolation_national_hex_fallback_is_valid_sql() {
        let value = [Value::Bytes("\u{4f60}'".as_bytes().to_vec())];
        let plain = interpolate_emulated_sql("SELECT ?", &value, &[false], false, "gbk")
            .expect("plain renders");
        let national = interpolate_emulated_sql("SELECT ?", &value, &[true], false, "gbk")
            .expect("national renders");
        assert_eq!(plain, "SELECT 0xE4BDA027");
        assert_eq!(national, "SELECT CONVERT(_gbk 0xE4BDA027 USING utf8mb3)");
        assert!(!national.contains("N0x"));
    }

    /// A national string that escapes cleanly keeps the `N'...'` form, also on gbk,
    /// and an empty national string is `N''`, never a bare `0x`.
    #[test]
    fn emulated_interpolation_national_without_fallback_keeps_the_prefix() {
        let value = [Value::Bytes(b"it's".to_vec())];
        let rendered = interpolate_emulated_sql("SELECT ?", &value, &[true], false, "gbk")
            .expect("renders");
        assert_eq!(rendered, "SELECT N'it\\'s'");
        let empty = [Value::Bytes(Vec::new())];
        let rendered = interpolate_emulated_sql("SELECT ?", &empty, &[true], false, "gbk")
            .expect("renders");
        assert_eq!(rendered, "SELECT N''");
    }

    /// Non-UTF-8 national bytes and non-string values: bytes use the converted hex
    /// form, and a national flag on an integer or NULL adds no `N` (php only
    /// prefixes strings), so `N7` / `NNULL` can no longer be produced.
    #[test]
    fn emulated_interpolation_national_flag_only_prefixes_strings() {
        let raw = [Value::Bytes(vec![0xBF, 0x27])];
        let rendered = interpolate_emulated_sql("SELECT ?", &raw, &[true], false, "gbk")
            .expect("renders");
        assert_eq!(rendered, "SELECT CONVERT(_gbk 0xBF27 USING utf8mb3)");
        let rendered = interpolate_emulated_sql(
            "SELECT ?, ?",
            &[Value::Int(7), Value::NULL],
            &[true, true],
            false,
            "utf8mb4",
        )
        .expect("renders");
        assert_eq!(rendered, "SELECT 7, NULL");
    }

    /// Extracts the `Cell::Text` payload, or fails naming the wrong variant (no
    /// `Debug` derive on `Cell` elsewhere in the bridge, so this keeps the tests
    /// below from requiring one just for a panic message).
    fn expect_text(cell: Cell) -> String {
        match cell {
            Cell::Text(s) => s,
            Cell::Int(_) => panic!("expected Cell::Text, got Cell::Int"),
            Cell::Null => panic!("expected Cell::Text, got Cell::Null"),
            Cell::Float(_) => panic!("expected Cell::Text, got Cell::Float"),
            Cell::Bytes(_) => panic!("expected Cell::Text, got Cell::Bytes"),
        }
    }

    /// Extracts the `Cell::Int` payload, or fails naming the wrong variant.
    fn expect_int(cell: Cell) -> i64 {
        match cell {
            Cell::Int(v) => v,
            Cell::Text(_) => panic!("expected Cell::Int, got Cell::Text"),
            Cell::Null => panic!("expected Cell::Int, got Cell::Null"),
            Cell::Float(_) => panic!("expected Cell::Int, got Cell::Float"),
            Cell::Bytes(_) => panic!("expected Cell::Int, got Cell::Bytes"),
        }
    }

    /// P2-2: a `BIGINT UNSIGNED` value at or below `i64::MAX` decodes as a plain
    /// `Cell::Int` — the common case, unaffected by the overflow fix below.
    #[test]
    fn bigint_unsigned_within_i64_max_decodes_to_int() {
        let u = i64::MAX as u64;
        assert_eq!(expect_int(decode_value(Value::UInt(u), ColKind::Other)), i64::MAX);
    }

    /// P2-2 (mandatory unit test, no server needed): a `BIGINT UNSIGNED` value
    /// above `i64::MAX` must decode to the exact decimal numeric string rather
    /// than silently wrapping negative through an `as i64` cast.
    #[test]
    fn bigint_unsigned_above_i64_max_decodes_to_numeric_string() {
        let u = u64::MAX;
        assert_eq!(
            expect_text(decode_value(Value::UInt(u), ColKind::Other)),
            "18446744073709551615"
        );
        // The tightest regression check for the `>` boundary comparison: one
        // past `i64::MAX` must already take the text path.
        let boundary = i64::MAX as u64 + 1;
        assert_eq!(
            expect_text(decode_value(Value::UInt(boundary), ColKind::Other)),
            boundary.to_string()
        );
    }

    /// P0-D (mandatory unit test, no server needed): `BIT` and `GEOMETRY`
    /// columns must classify as `ColKind::Binary` so `decode_value` routes them
    /// through the byte-preserving `Cell::Bytes` path instead of the lossy
    /// `String::from_utf8_lossy` path used for `ColKind::Other` — otherwise a
    /// `BIT(8)` value like `0xFF` decodes as a 3-byte U+FFFD replacement
    /// character instead of the original byte. Neither type depends on the
    /// character set, so the default (0) is left as-is.
    #[test]
    fn bit_and_geometry_columns_classify_as_binary() {
        assert_eq!(
            ColKind::from_column(&Column::new(ColumnType::MYSQL_TYPE_BIT)),
            ColKind::Binary
        );
        assert_eq!(
            ColKind::from_column(&Column::new(ColumnType::MYSQL_TYPE_GEOMETRY)),
            ColKind::Binary
        );
    }

    /// P1 (mandatory unit test, no server needed): `VARBINARY`/`BINARY` columns
    /// arrive as `MYSQL_TYPE_VAR_STRING`/`MYSQL_TYPE_STRING` — the exact same
    /// `ColumnType` a `VARCHAR`/`CHAR` column uses — so only the charset-63
    /// (`binary` collation) marker tells them apart. A charset-63 `VAR_STRING`/
    /// `STRING` column must classify as `ColKind::Binary`; the same `ColumnType`
    /// under a real text charset (e.g. utf8mb4 = 45) must classify as `Other`, so
    /// a genuine `VARCHAR`/`CHAR` keeps decoding through the text path.
    #[test]
    fn varbinary_and_binary_columns_classify_by_charset_not_type() {
        let varbinary = Column::new(ColumnType::MYSQL_TYPE_VAR_STRING)
            .with_character_set(MYSQL_BINARY_CHARSET);
        assert_eq!(ColKind::from_column(&varbinary), ColKind::Binary);

        let binary =
            Column::new(ColumnType::MYSQL_TYPE_STRING).with_character_set(MYSQL_BINARY_CHARSET);
        assert_eq!(ColKind::from_column(&binary), ColKind::Binary);

        let varchar_utf8mb4 =
            Column::new(ColumnType::MYSQL_TYPE_VAR_STRING).with_character_set(45);
        assert_eq!(ColKind::from_column(&varchar_utf8mb4), ColKind::Other);
    }

    /// mysqlnd's charset table: names match case-insensitively to their canonical spelling,
    /// `utf8mb3` and non-identifiers are unknown, and `utf8mb4` announces collation 45.
    #[test]
    fn mysqlnd_charset_table_matches_php() {
        assert_eq!(mysqlnd_charset_name("LATIN1"), Some("latin1"));
        assert_eq!(mysqlnd_charset_name("utf8"), Some("utf8"));
        assert_eq!(mysqlnd_charset_name("utf8mb3"), None);
        assert_eq!(mysqlnd_charset_name("utf-8"), None);
        assert_eq!(mysqlnd_charset_collation("utf8mb4"), Some(45));
        assert_eq!(mysqlnd_charset_collation("Latin1"), Some(8));
        assert_eq!(mysqlnd_charset_collation("gb18030"), Some(248));
    }

    /// `sql_may_return_several_sets` finds `CALL` and `EXECUTE` behind whitespace and inert
    /// comments, answers `true` for any leading MySQL / MariaDB executable comment (active or
    /// not, empty or not), and nothing else: an identifier that merely starts with the keyword
    /// and a keyword inside an inert comment are rejected.
    #[test]
    fn sql_may_return_several_sets_sees_through_executable_comments() {
        assert!(sql_may_return_several_sets("CALL p()"));
        assert!(sql_may_return_several_sets(" /* hint */ call p()"));
        assert!(sql_may_return_several_sets("/*!50000 CALL p() */"));
        assert!(sql_may_return_several_sets("/*! CALL p() */"));
        assert!(sql_may_return_several_sets("/*M!100100 CALL p() */"));
        assert!(sql_may_return_several_sets("-- x\n/*!50000 CALL p() */"));
        assert!(sql_may_return_several_sets("EXECUTE s"));
        assert!(sql_may_return_several_sets("/*!50000 execute s */"));
        assert!(!sql_may_return_several_sets("CALLBACK()"));
        assert!(!sql_may_return_several_sets("EXECUTED()"));
        assert!(!sql_may_return_several_sets("/* CALL p() */ SELECT 1"));
        assert!(sql_may_return_several_sets("--\nCALL p()"));
        assert!(sql_may_return_several_sets("--\x01\nCALL p()"));
        assert!(sql_may_return_several_sets("--\x7f x\nCALL p()"));
        assert!(!sql_may_return_several_sets("--x\nCALL p()"));
        assert!(sql_may_return_several_sets("/*! */ CALL p()"));
        assert!(sql_may_return_several_sets("/*!99999 SELECT 1 */ CALL p()"));
        assert!(sql_may_return_several_sets("/*!50000 SELECT 1 */"));
        assert!(!sql_may_return_several_sets("SELECT 1"));
        assert!(!sql_may_return_several_sets(""));
    }

    /// P0-C (mandatory unit test, no server needed): `sql_is_call_statement`
    /// recognizes `CALL` case-insensitively and with leading whitespace, but
    /// rejects a bare `CALLBACK(...)`-style identifier that merely starts with
    /// the same four letters, and any non-`CALL` statement.
    #[test]
    fn sql_is_call_statement_detects_call_only() {
        assert!(sql_is_call_statement("CALL my_call_sp()"));
        assert!(sql_is_call_statement("  call my_call_sp(?, ?)"));
        assert!(sql_is_call_statement("Call\tmy_call_sp()"));
        assert!(!sql_is_call_statement("CALLBACK()"));
        assert!(!sql_is_call_statement("SELECT 1"));
        assert!(!sql_is_call_statement("INSERT INTO t VALUES (1)"));
        assert!(!sql_is_call_statement(""));
    }

    /// F-MY-05 (re-opens P0-C for the commented variant): the server ignores
    /// whatever leads a statement, so a `CALL` behind an optimizer hint or a note
    /// is still a stored-procedure call. Recognizing only past the whitespace left
    /// those flagged non-`CALL`, which fed the prelude the genuine (but meaningless)
    /// prepare-time column count of `0` and routed a row-producing procedure into
    /// the no-result DML branch — dropping its first row. All three comment forms
    /// are covered, interleaved with whitespace and with each other.
    ///
    /// The negative half is the load-bearing one for the skipping logic itself: a
    /// leading comment must never make an ordinary statement LOOK like a `CALL`,
    /// whether the word appears inside the comment or not. And a bare `--` with no
    /// trailing whitespace is not a MySQL comment at all (it is the arithmetic
    /// `- -`, unlike PostgreSQL), so nothing behind it may be skipped. An
    /// unterminated block comment swallows the rest of the statement, leaving no
    /// keyword to test — also not a `CALL`.
    #[test]
    fn sql_is_call_statement_skips_leading_comments() {
        assert!(sql_is_call_statement("/* hint */ CALL p()"));
        assert!(sql_is_call_statement("-- note\nCALL p()"));
        assert!(sql_is_call_statement("# note\ncall p(?)"));
        assert!(sql_is_call_statement("  /* a */ -- b\n\t/* c */\nCALL p()"));
        assert!(!sql_is_call_statement("/* CALL */ SELECT 1"));
        assert!(!sql_is_call_statement("-- CALL p()\nSELECT 1"));
        assert!(!sql_is_call_statement("# CALL p()\nSELECT 1"));
        assert!(!sql_is_call_statement("--CALL p()"));
        assert!(!sql_is_call_statement("/* unterminated CALL p()"));
    }

    /// P2-1: a `connect_timeout=<secs>` DSN key (as the prelude folds in
    /// alongside `user=`/`password=` when `PDO::ATTR_TIMEOUT` is set) parses into
    /// the `mysql` client's `tcp_connect_timeout` option. Pure DSN-parsing logic,
    /// no server needed — `build_opts` never dials out. The explicit `5` also
    /// proves it WINS over F-CORE-10's 30 s default below.
    #[test]
    fn build_opts_maps_connect_timeout_dsn_key() {
        let (opts, _charset) =
            build_opts("mysql:host=localhost;dbname=testdb;connect_timeout=5", false, false).unwrap();
        let opts: mysql::Opts = opts.into();
        assert_eq!(opts.get_tcp_connect_timeout(), Some(Duration::from_secs(5)));
    }

    /// F-CORE-10: a DSN with no `connect_timeout` key (and no `PDO::ATTR_TIMEOUT`,
    /// which the prelude folds into that same key) still gets php-src's
    /// unconditional 30 s connect timeout — `mysql_driver.c:755,784` defaults
    /// `PDO_ATTR_TIMEOUT` to 30 and always passes it to
    /// `mysql_options(MYSQL_OPT_CONNECT_TIMEOUT, …)`. Leaving it unset (as this
    /// previously asserted) fell back on the OS TCP timeout, hanging a connection
    /// to a black-holed host far longer than real PHP does.
    #[test]
    fn build_opts_defaults_connect_timeout_to_30s() {
        let (opts, _charset) =
            build_opts("mysql:host=localhost;dbname=testdb", false, false).unwrap();
        let opts: mysql::Opts = opts.into();
        assert_eq!(
            opts.get_tcp_connect_timeout(),
            Some(Duration::from_secs(DEFAULT_CONNECT_TIMEOUT_SECS))
        );
    }

    /// Packed PDO driver options preserve supported TLS selections and validate
    /// mysqli's `MYSQLI_OPT_READ_TIMEOUT` travels as `iotimeout=<secs>`; zero or a
    /// malformed value means "no timeout", like mysqlnd's default.
    #[test]
    fn driver_options_parse_the_socket_io_timeout() {
        let options = parse_driver_options("iotimeout=7;").expect("iotimeout parses");
        assert_eq!(options.io_timeout_secs, Some(7));
        let options = parse_driver_options("iotimeout=0;").expect("zero parses");
        assert_eq!(options.io_timeout_secs, None);
        let options = parse_driver_options("iotimeout=x;").expect("junk is ignored");
        assert_eq!(options.io_timeout_secs, None);
    }

    /// a caller-supplied authentication key path before the handshake.
    #[test]
    fn driver_options_parse_supported_flags_and_security_paths() {
        let options = parse_driver_options(
            "local=1;compress=1;ignore=1;multi=0;buffered=0;capath=/tmp/mysql-ca;cipher=ECDHE-RSA-AES128-GCM-SHA256;",
        )
        .expect("supported PDO MySQL options should parse");
        assert!(options.local_infile);
        assert!(options.compress);
        assert!(options.ignore_space);
        assert!(!options.multi_statements);
        assert!(!options.buffered_query);
        assert_eq!(options.ssl_ca_path, Some(PathBuf::from("/tmp/mysql-ca")));
        assert_eq!(
            options.ssl_cipher.as_deref(),
            Some("ECDHE-RSA-AES128-GCM-SHA256")
        );
        let error = parse_driver_options("serverkey=/tmp/key.pem;")
            .expect_err("a missing server public key must fail loudly");
        assert!(error.contains("ATTR_SERVER_PUBLIC_KEY"));
    }

    /// `ATTR_SSL_CAPATH` is translated from an OpenSSL-style CA directory into
    /// the multi-certificate PEM file accepted by the mysql crate's rustls path.
    #[test]
    fn ssl_capath_builds_a_sorted_temporary_pem_bundle() {
        static NEXT_TEST_DIR: AtomicU64 = AtomicU64::new(1);
        let id = NEXT_TEST_DIR.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "elephc-pdo-capath-test-{}-{id}",
            std::process::id()
        ));
        fs::create_dir(&dir).expect("create CA directory fixture");
        let direct = dir.join("direct.pem");
        fs::write(&direct, b"-----BEGIN CERTIFICATE-----\nDIRECT\n-----END CERTIFICATE-----\n")
            .expect("write direct CA fixture");
        fs::write(
            dir.join("02-second.pem"),
            b"-----BEGIN CERTIFICATE-----\nSECOND\n-----END CERTIFICATE-----\n",
        )
        .expect("write second directory CA fixture");
        fs::write(
            dir.join("01-first.crt"),
            b"-----BEGIN CERTIFICATE-----\nFIRST\n-----END CERTIFICATE-----\n",
        )
        .expect("write first directory CA fixture");
        fs::write(dir.join("README"), b"not a certificate")
            .expect("write ignored non-PEM fixture");

        let (config, bundle) = normalize_ssl_ca_sources(
            &format!("ca={};verify=1;", direct.display()),
            Some(&dir),
        )
        .expect("normalize CA sources");
        let bundle = bundle.expect("CAPATH must create a temporary bundle");
        let contents = fs::read_to_string(&bundle.path).expect("read temporary CA bundle");
        assert!(contents.contains("DIRECT"));
        let first = contents.find("FIRST").expect("first CA present");
        let second = contents.find("SECOND").expect("second CA present");
        assert!(first < second, "directory certificates must be deterministic");
        assert!(config.starts_with(&format!("ca={};", bundle.path.display())));
        assert!(config.ends_with("verify=1;"));

        drop(bundle);
        fs::remove_dir_all(&dir).expect("remove CA directory fixture");
    }

    /// `ATTR_IGNORE_SPACE` reaches the MySQL handshake capability only when
    /// requested, alongside but independently from `ATTR_FOUND_ROWS`.
    #[test]
    fn build_opts_sets_ignore_space_capability() {
        let (opts, _) =
            build_opts("mysql:host=localhost;dbname=testdb", false, true).unwrap();
        let opts: mysql::Opts = opts.into();
        assert!(
            opts.get_additional_capabilities()
                .contains(CapabilityFlags::CLIENT_IGNORE_SPACE)
        );
    }

    /// Multi-statement detection ignores semicolons inside every quoted/comment
    /// region and accepts one trailing separator, while finding real second SQL.
    #[test]
    fn multi_statement_detection_is_sql_aware() {
        assert!(!sql_has_multiple_statements(b"SELECT ';';", false, "utf8mb4"));
        assert!(!sql_has_multiple_statements(
            b"SELECT 1 /* ; SELECT 2 */; -- tail ;\n",
            false,
            "utf8mb4",
        ));
        assert!(sql_has_multiple_statements(b"SELECT 1; SELECT 2", false, "utf8mb4"));
        assert!(sql_has_multiple_statements(b"SELECT `a;b`; CALL p()", false, "utf8mb4"));
    }

    /// A `/*! ... */` version-gated executable comment is live SQL, so a `;`
    /// inside it separates statements and must be detected — a plain `/* */`
    /// comment stays inert.
    #[test]
    fn multi_statement_detection_sees_executable_comments() {
        assert!(sql_has_multiple_statements(b"SELECT 1/*!;DROP TABLE t*/", false, "utf8mb4"));
        assert!(sql_has_multiple_statements(
            b"SELECT 1 /*!50000 ; SELECT 2 */",
            false,
            "utf8mb4",
        ));
        assert!(!sql_has_multiple_statements(b"SELECT 1 /* ; SELECT 2 */", false, "utf8mb4"));
    }

    /// SECURITY: MariaDB's `/*M! ... */` (and versioned `/*M!NNNNNN ...`)
    /// executable comment is live SQL exactly like MySQL's `/*!`, so a `;`
    /// inside it separates statements and must be detected. The marker is
    /// case-sensitive on the server (verified against MariaDB 11.8:
    /// `SELECT 1/*M! +41*/` returns 42, `/*m!` returns 1), so a lowercase
    /// `/*m!` stays an inert comment here too — treating it as live would
    /// shift `?` placeholder positions for legitimate queries.
    #[test]
    fn multi_statement_detection_sees_mariadb_executable_comments() {
        assert!(sql_has_multiple_statements(b"SELECT 1/*M!;DROP TABLE t*/", false, "utf8mb4"));
        assert!(sql_has_multiple_statements(
            b"SELECT 1 /*M!100000 ; SELECT 2 */",
            false,
            "utf8mb4",
        ));
        assert!(!sql_has_multiple_statements(b"SELECT 1 /*m! ; SELECT 2 */", false, "utf8mb4"));
    }

    /// SECURITY: the multi-statement scanner must lex string literals like the
    /// SERVER under a GBK-family charset — a `<lead><0x5C>` inside a literal is
    /// ONE character, so a charset-blind scanner would treat the `0x5C` as an
    /// escape, skip the closing quote, and miss the trailing `;`. With the
    /// charset consulted, the second statement is detected; on a non-GBK charset
    /// (or under NO_BACKSLASH_ESCAPES) the same bytes are correctly not multi.
    #[test]
    fn multi_statement_detection_is_charset_aware() {
        // <BF><5C> = one GBK char; the ' after it really closes the literal, so
        // the ; is a real statement separator (raw bytes — not valid UTF-8).
        let attack: &[u8] = b"SELECT '\xBF\x5C' ; DROP TABLE t";
        assert!(
            sql_has_multiple_statements(attack, false, "gbk"),
            "gbk: <BF><5C> is one char, so the ; is a real separator"
        );
        // Under NO_BACKSLASH_ESCAPES the 0x5C is never an escape, so even a
        // charset-blind scan sees the closing quote — still multi.
        assert!(sql_has_multiple_statements(attack, true, "gbk"));
        // On latin1 the 0x5C IS a backslash escape (escapes the closing quote),
        // so the literal runs on and there is genuinely no second statement.
        assert!(!sql_has_multiple_statements(attack, false, "latin1"));
    }

    /// Charset-aware escaping matches php's `mysql_real_escape_string`
    /// byte-for-byte for the whole dangerous-charset family — captured from real
    /// PHP 8.4 + MariaDB for input `BF 5C 27 41` and `BF 41`. The per-charset
    /// lead/trail bands matter: a single band would re-open the breakout on
    /// sjis/cp932/euckr/ujis (0xBF not a lead there, or 0x5C not a valid trail).
    #[test]
    fn real_escape_matches_php_per_charset() {
        // (charset, escape(BF 5C 27 41), escape(BF 41)) — php-captured bytes.
        let vectors: &[(&str, &[u8], &[u8])] = &[
            // 0xBF5C is a char (copied raw); the quote is escaped.
            ("gbk", &[0xBF, 0x5C, 0x5C, 0x27, 0x41], &[0xBF, 0x41]),
            ("big5", &[0xBF, 0x5C, 0x5C, 0x27, 0x41], &[0xBF, 0x41]),
            // 0xBF is not an sjis/cp932 lead → copied raw; backslash + quote escaped.
            ("sjis", &[0xBF, 0x5C, 0x5C, 0x5C, 0x27, 0x41], &[0xBF, 0x41]),
            ("cp932", &[0xBF, 0x5C, 0x5C, 0x5C, 0x27, 0x41], &[0xBF, 0x41]),
            // 0xBF is a lead but 0x5C/0x41 are not valid trails → the lead is escaped.
            ("euckr", &[0x5C, 0xBF, 0x5C, 0x5C, 0x5C, 0x27, 0x41], &[0x5C, 0xBF, 0x41]),
            ("ujis", &[0x5C, 0xBF, 0x5C, 0x5C, 0x5C, 0x27, 0x41], &[0x5C, 0xBF, 0x41]),
            ("gb2312", &[0x5C, 0xBF, 0x5C, 0x5C, 0x5C, 0x27, 0x41], &[0x5C, 0xBF, 0x41]),
            // ASCII-safe: 0xBF copied raw, backslash + quote escaped.
            ("utf8mb4", &[0xBF, 0x5C, 0x5C, 0x5C, 0x27, 0x41], &[0xBF, 0x41]),
        ];
        for (cs, want_full, want_short) in vectors {
            assert_eq!(
                my_real_escape(&[0xBF, 0x5C, 0x27, 0x41], cs, false),
                want_full.to_vec(),
                "{cs}: BF 5C 27 41"
            );
            assert_eq!(
                my_real_escape(&[0xBF, 0x41], cs, false),
                want_short.to_vec(),
                "{cs}: BF 41"
            );
        }
        // NO_BACKSLASH_ESCAPES: only the quote is doubled, backslash left literal.
        assert_eq!(my_real_escape(b"a'b\\c", "gbk", true), b"a''b\\c".to_vec());
    }

    /// SAFETY invariant across every dangerous charset and every possible lead
    /// byte: a lead byte followed by a bare quote or backslash never leaves that
    /// quote/backslash unescaped in the output (the breakout is closed for all).
    #[test]
    fn real_escape_never_leaks_a_quote_or_backslash() {
        for cs in ["gbk", "big5", "sjis", "cp932", "euckr", "ujis", "gb2312", "gb18030"] {
            for lead in 0x80u8..=0xFFu8 {
                for &special in &[b'\'', b'\\'] {
                    // Three-byte probe <lead><special><quote>: the breakout is a
                    // lead byte SWALLOWING the special so a following bare quote
                    // escapes the literal, so the trailing quote is essential.
                    let out = my_real_escape(&[lead, special, b'\''], cs, false);
                    // Reconstruct: every `special` in the output must be preceded
                    // by a backslash OR be part of a copied 2-byte char whose
                    // lead is not a charset lead byte reachable as a fake pair.
                    // Simplest sound check: the count of UNescaped specials is 0.
                    let mut j = 0;
                    let mut unescaped = 0;
                    while j < out.len() {
                        if out[j] == b'\\' {
                            j += 2; // skip the escaped byte
                            continue;
                        }
                        if out[j] == special {
                            unescaped += 1;
                        }
                        j += 1;
                    }
                    assert_eq!(
                        unescaped, 0,
                        "{cs}: lead {lead:#x} + {:#x} left an unescaped byte in {out:x?}",
                        special
                    );
                }
            }
        }
    }

    /// The multibyte classifier keys on the leading name token: the dangerous
    /// family is recognized, ASCII-safe charsets are not.
    #[test]
    fn multibyte_charset_classification() {
        for cs in ["gbk", "GBK", "big5", "sjis", "cp932", "gb18030", "euckr", "ujis", "gb2312"] {
            assert!(mb_charset(cs).is_some(), "{cs} should be multibyte-dangerous");
        }
        for cs in ["utf8mb4", "utf8", "latin1", "ascii", "binary", "utf8mb4_general_ci"] {
            assert!(mb_charset(cs).is_none(), "{cs} should be ASCII-safe");
        }
    }

    /// Charset tracking recognizes every spelling that changes the CLIENT
    /// charset — the one that governs how the server lexes escaped literals.
    #[test]
    fn set_names_charset_tracking() {
        // High-level forms.
        assert_eq!(charset_after_set_names("SET NAMES gbk").as_deref(), Some("gbk"));
        assert_eq!(charset_after_set_names("set names GBK").as_deref(), Some("gbk"));
        assert_eq!(
            charset_after_set_names("SET NAMES utf8mb4 COLLATE utf8mb4_bin").as_deref(),
            Some("utf8mb4")
        );
        assert_eq!(charset_after_set_names("SET CHARACTER SET sjis").as_deref(), Some("sjis"));
        // Direct character_set_client assignment: bare, quoted, @@, SESSION.
        assert_eq!(charset_after_set_names("SET character_set_client = gbk").as_deref(), Some("gbk"));
        assert_eq!(charset_after_set_names("SET character_set_client=gbk").as_deref(), Some("gbk"));
        assert_eq!(charset_after_set_names("SET @@character_set_client = 'gbk'").as_deref(), Some("gbk"));
        assert_eq!(charset_after_set_names("SET SESSION character_set_client = \"gbk\"").as_deref(), Some("gbk"));
        assert_eq!(charset_after_set_names("set @@session.character_set_client=big5").as_deref(), Some("big5"));
        // Not the client charset (do not affect literal parsing) → not tracked.
        assert_eq!(charset_after_set_names("SET character_set_connection = gbk").as_deref(), None);
        assert_eq!(charset_after_set_names("SET character_set_results = gbk").as_deref(), None);
        assert_eq!(charset_after_set_names("SET GLOBAL character_set_client = gbk").as_deref(), None);
        assert_eq!(charset_after_set_names("SET @@GLOBAL.character_set_client = gbk").as_deref(), None);
        assert_eq!(charset_after_set_names("SELECT 1").as_deref(), None);
    }

    /// P2-3: a `charset=<name>` DSN key is captured (for `MyConn::open` to turn
    /// into a `SET NAMES <name>` init statement), validated to plain identifier
    /// characters so it cannot inject SQL into that generated statement.
    #[test]
    fn build_opts_captures_valid_charset() {
        let (_opts, charset) =
            build_opts(
                "mysql:host=localhost;dbname=testdb;charset=utf8mb4",
                false,
                false,
            )
            .unwrap();
        assert_eq!(charset.as_deref(), Some("utf8mb4"));
    }

    /// A `charset` value containing anything beyond `[A-Za-z0-9_]` (e.g. an
    /// attempted SQL-injection payload embedded in the DSN's `charset=` value —
    /// a `;` in the payload would already be defused by the DSN's own
    /// semicolon-segmented parsing, so this uses a quote/space payload that
    /// stays within the one `charset=` segment) is dropped rather than reaching
    /// the generated `SET NAMES` statement.
    #[test]
    fn build_opts_rejects_charset_with_unsafe_characters() {
        let (_opts, charset) = build_opts(
            "mysql:host=localhost;dbname=testdb;charset=utf8mb4' OR '1'='1",
            false,
            false,
        )
        .unwrap();
        assert_eq!(charset, None);
    }

    /// A DSN with no `charset` key leaves it unset.
    #[test]
    fn build_opts_leaves_charset_unset_by_default() {
        let (_opts, charset) =
            build_opts("mysql:host=localhost;dbname=testdb", false, false).unwrap();
        assert_eq!(charset, None);
    }

    /// F-CORE-02: the prelude percent-encodes a constructor-supplied password
    /// containing ';' and '%' (here `a;b%c` -> `a%3Bb%25c`) before folding it
    /// into the DSN, so it survives `body.split(';')` intact instead of
    /// truncating at the embedded ';'. `build_opts` must undo that encoding —
    /// `%3B` back to ';', `%25` back to '%' — landing on the original value.
    #[test]
    fn build_opts_percent_decodes_a_password_containing_semicolon_and_percent() {
        let (opts, _charset) = build_opts(
            "mysql:host=127.0.0.1;user=admin;password=a%3Bb%25c",
            false,
            false,
        )
        .unwrap();
        let opts: mysql::Opts = opts.into();
        assert_eq!(opts.get_user(), Some("admin"));
        assert_eq!(opts.get_pass(), Some("a;b%c"));
    }

    /// The percent-decoding above must be a no-op for a credential with no '%'
    /// byte at all — the common case — so it round-trips byte-identical.
    #[test]
    fn build_opts_leaves_a_plain_password_byte_identical() {
        let (opts, _charset) =
            build_opts(
                "mysql:host=127.0.0.1;user=admin;password=secret",
                false,
                false,
            )
            .unwrap();
        let opts: mysql::Opts = opts.into();
        assert_eq!(opts.get_pass(), Some("secret"));
    }

    /// An empty SSL config is always a no-op (plaintext), regardless of feature.
    #[test]
    fn apply_ssl_opts_empty_is_noop() {
        assert!(apply_ssl_opts(OptsBuilder::new(), "", None).is_ok());
    }

    /// In a custom build without `mysql-tls`, a non-empty SSL config fails loudly
    /// so a program that asked for TLS is not silently downgraded to plaintext.
    #[cfg(not(feature = "mysql-tls"))]
    #[test]
    fn apply_ssl_opts_requires_feature_when_configured() {
        // `OptsBuilder` has no `Debug`, so match rather than `unwrap_err`.
        for (config, cipher) in [
            ("ca=/etc/ca.pem", None),
            ("", Some("ECDHE-RSA-AES128-GCM-SHA256")),
        ] {
            match apply_ssl_opts(OptsBuilder::new(), config, cipher) {
                Ok(_) => panic!("expected an error when the mysql-tls feature is disabled"),
                Err(err) => assert!(err.contains("mysql-tls"), "unexpected error: {err}"),
            }
        }
    }

    /// With `mysql-tls`, a packed config is parsed into `SslOpts` and attached
    /// without panicking (the ring provider installs on demand).
    #[cfg(feature = "mysql-tls")]
    #[test]
    fn apply_ssl_opts_builds_sslopts() {
        assert!(apply_ssl_opts(
            OptsBuilder::new(),
            "ca=/etc/ca.pem;verify=0",
            Some("ECDHE-RSA-AES128-GCM-SHA256")
        )
        .is_ok());
    }

    /// F-MY-08 (mandatory unit test, no server needed): the wire-type -> `native_type`
    /// mapping backing `getColumnMeta()`'s MySQL branch is php-src's `type_to_name_native`
    /// (`ext/pdo_mysql/mysql_statement.c:716-770`), whose `PDO_MYSQL_NATIVE_TYPE_NAME(x)`
    /// macro STRINGIFIES THE `MYSQL_TYPE_` SUFFIX. The names therefore do NOT match the SQL
    /// keyword a user wrote, and that is the whole point of pinning them: an `INT` column
    /// reports `LONG`, a `TINYINT` reports `TINY`, a `BIGINT` reports `LONGLONG`, a
    /// `MEDIUMINT` reports `INT24`, a `VARCHAR` reports `VAR_STRING`, a `CHAR` reports
    /// `STRING`, and a modern `DECIMAL` reports `NEWDECIMAL` (plain `DECIMAL` is only the
    /// pre-5.0 legacy type). A "helpful" mapping to the SQL spelling would be a divergence
    /// from real PDO dressed up as a courtesy.
    #[test]
    fn native_type_name_matches_php_src_type_to_name_native() {
        // The counter-intuitive ones — where the wire name and the SQL keyword differ.
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_LONG), "LONG"); // INT
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_TINY), "TINY"); // TINYINT
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_LONGLONG), "LONGLONG"); // BIGINT
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_INT24), "INT24"); // MEDIUMINT
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_VAR_STRING), "VAR_STRING"); // VARCHAR
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_STRING), "STRING"); // CHAR
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_NEWDECIMAL), "NEWDECIMAL"); // DECIMAL

        // The ones that do read as expected, spot-checked across the type families.
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_SHORT), "SHORT");
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_BIT), "BIT");
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_BLOB), "BLOB");
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_JSON), "JSON");
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_DATETIME), "DATETIME");
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_NULL), "NULL");
    }

    /// F-MY-08, the `default:` arm: php-src's switch has no case for a server-INTERNAL type
    /// and `return NULL`s, which makes `pdo_mysql_stmt_col_meta` OMIT the `native_type` key
    /// entirely (`mysql_statement.c:812-815`). The bridge's neutral stand-in for that is the
    /// EMPTY STRING, and the empty string is load-bearing downstream: the prelude's
    /// `getColumnMeta()` only OVERRIDES its derived storage-class `native_type` when this
    /// returns something non-empty, so `""` is exactly what keeps SQLite's metadata (where
    /// this is never called with a real MySQL type) byte-identical.
    ///
    /// `MYSQL_TYPE_TIMESTAMP2`/`DATETIME2`/`TIME2` are the internal ones worth naming: the
    /// wire carries the plain `TIMESTAMP`/`DATETIME`/`TIME` codes, so these must never reach
    /// a real column — and if one somehow does, omitting the key beats inventing a name.
    #[test]
    fn native_type_name_is_empty_for_types_php_src_has_no_case_for() {
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_TIMESTAMP2), "");
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_DATETIME2), "");
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_TIME2), "");
        assert_eq!(native_type_name(ColumnType::MYSQL_TYPE_UNKNOWN), "");
    }

    /// Verifies default-mode MySQL double-quoted strings and backtick-quoted
    /// identifiers cannot expose colon text as PDO named placeholders.
    #[test]
    fn mysql_all_quote_forms_hide_literal_colons_from_placeholder_scanning() {
        let sql = r#"SELECT "value :literal", `column:literal`, :bound"#;
        let (translated, named, order, mixed) = translate_placeholders(sql, false);

        assert_eq!(translated, r#"SELECT "value :literal", `column:literal`, ?"#);
        assert_eq!(named.len(), 1);
        assert_eq!(named.get("bound"), Some(&1));
        assert_eq!(order, vec![1]);
        assert!(!mixed);
    }

    /// Verifies odd and even backslash runs preserve MySQL quote boundaries:
    /// an odd run escapes the quote, while an even run lets it close the string.
    #[test]
    fn mysql_backslash_run_parity_controls_quote_termination() {
        let cases = [
            (r"SELECT 'odd\' :literal', :bound", r"SELECT 'odd\' :literal', ?"),
            (r"SELECT 'even\\', :bound", r"SELECT 'even\\', ?"),
        ];

        for (sql, expected) in cases {
            let (translated, named, order, mixed) = translate_placeholders(sql, false);
            assert_eq!(translated, expected, "SQL fixture: {sql}");
            assert_eq!(named.len(), 1, "SQL fixture: {sql}");
            assert_eq!(named.get("bound"), Some(&1), "SQL fixture: {sql}");
            assert_eq!(order, vec![1], "SQL fixture: {sql}");
            assert!(!mixed, "SQL fixture: {sql}");
        }
    }
}
