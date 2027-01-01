//! Purpose:
//! The shared `extern "elephc_pdo"` declarations, kept apart from the PDO classes so that more
//! than one PHP surface (PDO, mysqli) can declare the same C-ABI bridge symbols.
//!
//! Called from:
//! - `crate::pdo_prelude::inject_bridge_externs` (idempotent prepend used by both the PDO and
//!   mysqli prelude injection paths).
//!
//! Key details:
//! - Symbol names are ABI and must not be renamed here.
//! - Declaring these externs is what makes the type checker record the `elephc_pdo` staticlib
//!   as a required library, so any surface that injects them links the bridge.
//! - `tests/fixtures/preludes/pdo_bridge_externs.php` is the PHP reference: a parity test keeps
//!   both equal.

use crate::parser::ast::CType::{self, *};
use crate::parser::ast::Program;
use crate::source::SourceMode;
use crate::synthetic_class::{extern_fn, prelude_declarations};

/// One bridge symbol: its name, its parameters and its result.
type BridgeSymbol = (&'static str, &'static [(&'static str, CType)], CType);

/// Every symbol of the bridge, in declaration order.
const SYMBOLS: &[BridgeSymbol] = &[
    ("elephc_pdo_available_driver_count", &[], Int),
    ("elephc_pdo_available_driver_name", &[("index", Int)], Str),
    ("elephc_pdo_ini_dsn_defined", &[("name", Str)], Int),
    ("elephc_pdo_ini_dsn_value", &[("name", Str)], Str),
    ("elephc_pdo_open", &[("dsn", Str)], Int),
    // v17 adds $sqlite_flags: the raw sqlite3_open_v2 flags for a `sqlite:` DSN
    // (0 = default READWRITE|CREATE), ignored for pgsql:/mysql: DSNs. Backs
    // Pdo\Sqlite::ATTR_OPEN_FLAGS (P1-10); a `file:` DSN body always gets
    // SQLITE_OPEN_URI OR-ed in bridge-side regardless of this value (P2-9).
    // v18 adds $my_init_command: one SQL statement run right after
    // authentication on a `mysql:` connection ("" = none), ignored for
    // sqlite:/pgsql: DSNs. Backs the minimal wiring for
    // Pdo\Mysql::ATTR_INIT_COMMAND (P1-9). $my_ssl_config (v19) is the packed
    // Pdo\Mysql::ATTR_SSL_* options ("ca=...;cert=...;key=...;verify=0|1", "" = no
    // TLS), applied to the mysql: ring-backed rustls backend (enabled by default;
    // custom minimal builds may omit `mysql-tls`); ignored for sqlite:/pgsql: DSNs — PostgreSQL carries its own
    // sslmode/sslrootcert in the DSN and needs no extra parameter.
    // v25 adds $my_found_rows and $persistent_key:
    // - $my_found_rows (F-MY-06): 1 when Pdo\Mysql::ATTR_FOUND_ROWS was set truthy in
    //   the constructor's $options, which makes the bridge negotiate
    //   CLIENT_FOUND_ROWS in the handshake so an UPDATE's rowCount() reports MATCHED
    //   rather than CHANGED rows (php-src mysql_driver.c:776-778). Ignored for
    //   sqlite:/pgsql: DSNs.
    // - $persistent_key (F-CORE-16): the user-supplied ATTR_PERSISTENT key string,
    //   which joins the DSN in the persistent pool's hash key exactly as php-src's
    //   pdo_dbh.c:389-404 does ("" = the plain boolean-persistent pool). Two
    //   persistent connections to the SAME DSN under DIFFERENT key strings are
    //   therefore distinct pooled entries, which is the whole point of the key.
    // v41 adds $my_driver_config, the packed pdo_mysql connection controls for
    // LOCAL INFILE, compression, IGNORE_SPACE, multi-statements, buffering,
    // CAPATH, cipher suites, and a caller-supplied authentication public key.
    (
        "elephc_pdo_open_persistent",
        &[
            ("dsn", Str),
            ("persistent", Int),
            ("sqlite_flags", Int),
            ("my_init_command", Str),
            ("my_ssl_config", Str),
            ("my_found_rows", Int),
            ("persistent_key", Str),
            ("my_driver_config", Str),
        ],
        Int,
    ),
    ("elephc_pdo_last_open_error", &[], Str),
    // v54: driver-native constructor diagnostics, populated by CLI and PDO_OCI.
    ("elephc_pdo_last_open_sqlstate", &[], Str),
    ("elephc_pdo_last_open_native_code", &[], Int),
    ("elephc_pdo_close", &[("conn", Int)], Void),
    ("elephc_pdo_release", &[("conn", Int), ("resetPgsqlSession", Int)], Void),
    // v35: unregisters every SQLite native callback before PHP descriptor roots
    // are released, including when the native handle remains in the persistent pool.
    ("elephc_pdo_clear_callbacks", &[("conn", Int)], Int),
    ("elephc_pdo_exec", &[("conn", Int), ("sql", Str)], Int),
    ("elephc_pdo_last_insert_id", &[("conn", Int), ("name", Str)], Int),
    ("elephc_pdo_changes", &[("conn", Int)], Int),
    ("elephc_pdo_begin", &[("conn", Int)], Int),
    ("elephc_pdo_commit", &[("conn", Int)], Int),
    ("elephc_pdo_rollback", &[("conn", Int)], Int),
    ("elephc_pdo_errcode", &[("conn", Int)], Int),
    ("elephc_pdo_errmsg", &[("conn", Int)], Str),
    // $emulated: 0 native prepare, 1 emulated (PDO placeholders), 2 MySQL raw text (mysqli).
    ("elephc_pdo_prepare", &[("conn", Int), ("sql", Str), ("emulated", Int)], Int),
    ("elephc_pdo_bind_parameter_index", &[("stmt", Int), ("name", Str)], Int),
    ("elephc_pdo_bind_int", &[("stmt", Int), ("idx", Int), ("val", Int)], Int),
    ("elephc_pdo_bind_double", &[("stmt", Int), ("idx", Int), ("val", Float)], Int),
    // v20 adds an explicit $len (the value's true byte length) to bind_text, so a
    // value with an embedded NUL byte binds in full instead of truncating at the
    // first NUL, and declares bind_blob (bridge-side since v7, but never called
    // from the prelude until now) so PDO::PARAM_LOB binds route to it.
    ("elephc_pdo_bind_text", &[("stmt", Int), ("idx", Int), ("val", Str), ("len", Int)], Int),
    // v32: MySQL national-character string binding for PARAM_STR_NATL/default mode.
    ("elephc_pdo_bind_text_national", &[("stmt", Int), ("idx", Int), ("val", Str), ("len", Int)], Int),
    ("elephc_pdo_bind_blob", &[("stmt", Int), ("idx", Int), ("data", Str), ("len", Int)], Int),
    ("elephc_pdo_bind_null", &[("stmt", Int), ("idx", Int)], Int),
    // v53+: native OCI/CLI input/output binds and their length-counted result bytes.
    ("elephc_pdo_bind_output", &[("stmt", Int), ("idx", Int), ("type", Int), ("maxLength", Int)], Int),
    ("elephc_pdo_output_data", &[("stmt", Int), ("idx", Int)], Int),
    ("elephc_pdo_output_is_lob", &[("stmt", Int), ("idx", Int)], Int),
    ("elephc_pdo_output_is_numeric", &[("stmt", Int), ("idx", Int)], Int),
    ("elephc_pdo_reset", &[("stmt", Int)], Int),
    ("elephc_pdo_clear_bindings", &[("stmt", Int)], Int),
    ("elephc_pdo_step", &[("stmt", Int)], Int),
    // v37: PostgreSQL scroll-cursor movement using PDO::FETCH_ORI_* semantics.
    ("elephc_pdo_step_oriented", &[("stmt", Int), ("orientation", Int), ("offset", Int)], Int),
    // v39: bytes owned by an executed PostgreSQL result.
    ("elephc_pdo_result_memory_size", &[("stmt", Int)], Int),
    // v34: advances through every MySQL protocol result set retained at execute time.
    ("elephc_pdo_next_rowset", &[("stmt", Int)], Int),
    ("elephc_pdo_column_count", &[("stmt", Int)], Int),
    ("elephc_pdo_column_name", &[("stmt", Int), ("i", Int)], Str),
    ("elephc_pdo_column_type", &[("stmt", Int), ("i", Int)], Int),
    ("elephc_pdo_column_int", &[("stmt", Int), ("i", Int)], Int),
    ("elephc_pdo_column_double", &[("stmt", Int), ("i", Int)], Float),
    // column_data_len/column_data_ptr are the length-counted TEXT/BLOB accessors
    // every fetch path goes through (columnValue()): the bytes are handed over as a
    // (pointer, length) pair copied in one go with ptr_read_string, so embedded NUL
    // bytes survive. v24 REMOVED the NUL-terminated `elephc_pdo_column_text` extern
    // that used to sit here (F-QUAL-03): it was dead code whose bridge side ran the
    // value through store_cstr, silently truncating at the first NUL — a trap for
    // whoever reached for the "obvious" text accessor. column_data_byte reads a
    // single byte and is kept as the compat/fallback path.
    ("elephc_pdo_column_data_len", &[("stmt", Int), ("i", Int)], Int),
    ("elephc_pdo_column_data_ptr", &[("stmt", Int), ("i", Int)], Ptr),
    ("elephc_pdo_column_data_byte", &[("stmt", Int), ("i", Int), ("offset", Int)], Int),
    ("elephc_pdo_finalize", &[("stmt", Int)], Int),
    ("elephc_pdo_driver_name", &[("conn", Int)], Str),
    // ABI v7 additions. SQLSTATE (W1) is per-connection and per-statement; the
    // statement error trio mirrors the connection-level errcode/errmsg/sqlstate.
    // set_busy_timeout/server_version back ATTR_TIMEOUT/ATTR_SERVER_VERSION (W5),
    // bind_bool binds a real boolean per driver (W5), and last_insert_id_text
    // renders a sequence id as text so oversized PostgreSQL values never truncate.
    ("elephc_pdo_sqlstate", &[("conn", Int)], Str),
    ("elephc_pdo_stmt_errcode", &[("stmt", Int)], Int),
    ("elephc_pdo_stmt_errmsg", &[("stmt", Int)], Str),
    ("elephc_pdo_stmt_sqlstate", &[("stmt", Int)], Str),
    ("elephc_pdo_stmt_sent_sql", &[("stmt", Int)], Str),
    ("elephc_pdo_bind_bool", &[("stmt", Int), ("idx", Int), ("val", Int)], Int),
    ("elephc_pdo_set_busy_timeout", &[("conn", Int), ("ms", Int)], Int),
    // v49: writable/readable PDO_DBLIB-specific connection attributes.
    ("elephc_pdo_dblib_set_attribute", &[("conn", Int), ("attribute", Int), ("value", Int)], Int),
    ("elephc_pdo_dblib_attribute_bool", &[("conn", Int), ("attribute", Int)], Int),
    ("elephc_pdo_dblib_os_errcode", &[("conn", Int)], Int),
    ("elephc_pdo_dblib_severity", &[("conn", Int)], Int),
    ("elephc_pdo_dblib_os_errmsg", &[("conn", Int)], Str),
    ("elephc_pdo_dblib_stmt_os_errcode", &[("stmt", Int)], Int),
    ("elephc_pdo_dblib_stmt_severity", &[("stmt", Int)], Int),
    ("elephc_pdo_dblib_stmt_os_errmsg", &[("stmt", Int)], Str),
    // v50: optional PDO_FIREBIRD connection attributes.
    ("elephc_pdo_firebird_set_attribute_int", &[("conn", Int), ("attribute", Int), ("value", Int)], Int),
    ("elephc_pdo_firebird_set_attribute_text", &[("conn", Int), ("attribute", Int), ("value", Str)], Int),
    ("elephc_pdo_firebird_attribute_int", &[("conn", Int), ("attribute", Int)], Int),
    ("elephc_pdo_firebird_attribute_text", &[("conn", Int), ("attribute", Int)], Str),
    ("elephc_pdo_firebird_column_pdo_type", &[("stmt", Int), ("column", Int)], Int),
    ("elephc_pdo_firebird_stmt_set_cursor_name", &[("stmt", Int), ("name", Str)], Int),
    ("elephc_pdo_firebird_stmt_cursor_name", &[("stmt", Int)], Str),
    // v51: optional PDO_ODBC connection and statement attributes.
    ("elephc_pdo_odbc_set_attribute", &[("conn", Int), ("attribute", Int), ("value", Int)], Int),
    ("elephc_pdo_odbc_attribute", &[("conn", Int), ("attribute", Int)], Int),
    ("elephc_pdo_odbc_stmt_set_cursor_name", &[("stmt", Int), ("name", Str)], Int),
    ("elephc_pdo_odbc_stmt_cursor_name", &[("stmt", Int)], Str),
    ("elephc_pdo_odbc_stmt_set_assume_utf8", &[("stmt", Int), ("enabled", Int)], Int),
    ("elephc_pdo_odbc_stmt_assume_utf8", &[("stmt", Int)], Int),
    // v52: optional PDO_OCI attributes and column metadata.
    ("elephc_pdo_oci_set_attribute_int", &[("conn", Int), ("attribute", Int), ("value", Int)], Int),
    ("elephc_pdo_oci_set_attribute_text", &[("conn", Int), ("attribute", Int), ("value", Str)], Int),
    ("elephc_pdo_oci_attribute_int", &[("conn", Int), ("attribute", Int)], Int),
    ("elephc_pdo_oci_column_pdo_type", &[("stmt", Int), ("column", Int)], Int),
    ("elephc_pdo_oci_column_scale", &[("stmt", Int), ("column", Int)], Int),
    ("elephc_pdo_oci_column_flags", &[("stmt", Int), ("column", Int)], Int),
    // v55: PECL PDO_INFORMIX's scale and UDT-only metadata parameter type.
    ("elephc_pdo_informix_column_scale", &[("stmt", Int), ("column", Int)], Int),
    ("elephc_pdo_informix_column_pdo_type", &[("stmt", Int), ("column", Int)], Int),
    // v56: PECL PDO_IBM 1.7.0 connection attributes and CLI column metadata.
    ("elephc_pdo_ibm_set_attribute_text", &[("conn", Int), ("attribute", Int), ("value", Str)], Int),
    ("elephc_pdo_ibm_attribute_text", &[("conn", Int), ("attribute", Int)], Str),
    ("elephc_pdo_ibm_attribute_int", &[("conn", Int), ("attribute", Int)], Int),
    ("elephc_pdo_ibm_column_scale", &[("stmt", Int), ("column", Int)], Int),
    ("elephc_pdo_ibm_column_pdo_type", &[("stmt", Int), ("column", Int)], Int),
    // v57: Microsoft PDO_SQLSRV 5.13.1 attributes and information arrays.
    ("elephc_pdo_sqlsrv_stmt_set_attribute", &[("stmt", Int), ("attribute", Int), ("value", Int)], Int),
    ("elephc_pdo_sqlsrv_stmt_configure", &[("stmt", Int), ("attribute", Int), ("value", Int)], Int),
    ("elephc_pdo_sqlsrv_stmt_attribute", &[("stmt", Int), ("attribute", Int)], Int),
    ("elephc_pdo_sqlsrv_column_is_datetime", &[("stmt", Int), ("column", Int)], Int),
    ("elephc_pdo_sqlsrv_info", &[("conn", Int), ("field", Int)], Str),
    ("elephc_pdo_sqlsrv_classification_pair_count", &[("stmt", Int), ("column", Int)], Int),
    (
        "elephc_pdo_sqlsrv_classification_text",
        &[
            ("stmt", Int),
            ("column", Int),
            ("pair", Int),
            ("field", Int),
        ],
        Str,
    ),
    ("elephc_pdo_sqlsrv_classification_pair_rank", &[("stmt", Int), ("column", Int), ("pair", Int)], Int),
    ("elephc_pdo_sqlsrv_classification_query_rank", &[("stmt", Int)], Int),
    // v58: official PDO_CUBRID connection attributes, schema API, metadata, and quoter.
    ("elephc_pdo_cubrid_set_attribute", &[("conn", Int), ("attribute", Int), ("value", Int)], Int),
    ("elephc_pdo_cubrid_attribute", &[("conn", Int), ("attribute", Int)], Int),
    ("elephc_pdo_cubrid_quote", &[("conn", Int), ("data", Str), ("length", Int)], Int),
    (
        "elephc_pdo_cubrid_bind_typed",
        &[
            ("stmt", Int),
            ("index", Int),
            ("data", Str),
            ("length", Int),
            ("typeName", Str),
            ("isSet", Int),
            ("pdoType", Int),
        ],
        Int,
    ),
    (
        "elephc_pdo_cubrid_schema",
        &[
            ("conn", Int),
            ("schemaType", Int),
            ("className", Str),
            ("attributeName", Str),
        ],
        Int,
    ),
    ("elephc_pdo_cubrid_column_scale", &[("stmt", Int), ("column", Int)], Int),
    ("elephc_pdo_cubrid_column_default", &[("stmt", Int), ("column", Int)], Str),
    ("elephc_pdo_server_version", &[("conn", Int)], Str),
    // ABI v36: the remaining generic PDO connection-information attributes.
    ("elephc_pdo_client_version", &[("conn", Int)], Str),
    ("elephc_pdo_server_info", &[("conn", Int)], Str),
    ("elephc_pdo_connection_status", &[("conn", Int)], Str),
    ("elephc_pdo_last_insert_id_text", &[("conn", Int), ("name", Str)], Str),
    // v8: driver-specific accessors. backend_pid backs Pdo\Pgsql::getPid();
    // warning_count backs Pdo\Mysql::getWarningCount(). Each returns 0 for a
    // connection of a different driver.
    ("elephc_pdo_backend_pid", &[("conn", Int)], Int),
    ("elephc_pdo_warning_count", &[("conn", Int)], Int),
    // v9: PostgreSQL large objects + COPY. lob_create returns the new OID as text
    // (empty on error); copy_out returns the raw COPY TO STDOUT text.
    ("elephc_pdo_lob_create", &[("conn", Int)], Str),
    ("elephc_pdo_lob_unlink", &[("conn", Int), ("oid", Str)], Int),
    ("elephc_pdo_copy_in", &[("conn", Int), ("copy_sql", Str), ("data", Str)], Int),
    ("elephc_pdo_copy_out", &[("conn", Int), ("copy_sql", Str)], Str),
    // v10: SQLite column declared-type (for getColumnMeta native_type) + extension
    // loading. column_decltype is empty for a non-SQLite/expression column.
    ("elephc_pdo_column_decltype", &[("stmt", Int), ("i", Int)], Str),
    ("elephc_pdo_load_extension", &[("conn", Int), ("path", Str)], Int),
    // v11: PostgreSQL LISTEN/NOTIFY poll — returns `channel\tpid\tpayload`, empty if
    // none within the timeout.
    ("elephc_pdo_get_notify", &[("conn", Int), ("timeout_ms", Int)], Str),
    // v12: whole-BLOB / legacy whole-large-object snapshots. blob_read (SQLite)
    // and lob_get (PostgreSQL compatibility) load the value into a shared buffer and return its
    // byte length (-1 on error); blob_byte reads one byte out of that
    // buffer. Since v24 the buffer is copied out in a single ptr_read_string through
    // blob_data_ptr (below) rather than drained a byte at a time, so blob_byte is now
    // only the fallback/compat accessor — both paths preserve embedded NUL bytes.
    (
        "elephc_pdo_blob_read",
        &[
            ("conn", Int),
            ("table", Str),
            ("column", Str),
            ("rowid", Int),
            ("dbname", Str),
        ],
        Int,
    ),
    ("elephc_pdo_lob_get", &[("conn", Int), ("oid", Str)], Int),
    ("elephc_pdo_blob_byte", &[("offset", Int)], Int),
    // v40: legacy whole-value binary-safe writeback for the internal seekable
    // BLOB/LOB wrappers. Both remain for ABI compatibility now that v45/v46
    // supply bounded PostgreSQL/SQLite operations.
    (
        "elephc_pdo_blob_write",
        &[
            ("conn", Int),
            ("table", Str),
            ("column", Str),
            ("rowid", Int),
            ("dbname", Str),
            ("data", Str),
            ("len", Int),
        ],
        Int,
    ),
    ("elephc_pdo_lob_put", &[("conn", Int), ("oid", Str), ("data", Str), ("len", Int)], Int),
    // v45: bounded PostgreSQL large-object I/O. `lob_size` transfers only a
    // scalar; `lob_read_at` fills the shared blob buffer with one requested
    // slice; `lob_write_at` patches one slice at its server-side offset.
    ("elephc_pdo_lob_size", &[("conn", Int), ("oid", Str)], Int),
    ("elephc_pdo_lob_read_at", &[("conn", Int), ("oid", Str), ("offset", Int), ("len", Int)], Int),
    (
        "elephc_pdo_lob_write_at",
        &[
            ("conn", Int),
            ("oid", Str),
            ("offset", Int),
            ("data", Str),
            ("len", Int),
        ],
        Int,
    ),
    // v46: bounded SQLite incremental-BLOB I/O. `blob_size` transfers only a
    // scalar; `blob_read_at` fills the shared blob buffer with one requested
    // slice; `blob_write_at` patches one fixed-size slice at its native offset.
    (
        "elephc_pdo_blob_size",
        &[
            ("conn", Int),
            ("table", Str),
            ("column", Str),
            ("rowid", Int),
            ("dbname", Str),
        ],
        Int,
    ),
    (
        "elephc_pdo_blob_read_at",
        &[
            ("conn", Int),
            ("table", Str),
            ("column", Str),
            ("rowid", Int),
            ("dbname", Str),
            ("offset", Int),
            ("len", Int),
        ],
        Int,
    ),
    (
        "elephc_pdo_blob_write_at",
        &[
            ("conn", Int),
            ("table", Str),
            ("column", Str),
            ("rowid", Int),
            ("dbname", Str),
            ("offset", Int),
            ("data", Str),
            ("len", Int),
        ],
        Int,
    ),
    // v13: custom SQLite collation registration (Pdo\Sqlite::createCollation). The
    // callable is decomposed at the PHP layer into its descriptor pointer and the
    // shared codegen collation adapter address, so this extern takes two plain `ptr`
    // args and never a `callable`. Returns 1 on success, 0 on error.
    (
        "elephc_pdo_create_collation",
        &[
            ("conn", Int),
            ("name", Str),
            ("descriptor", Ptr),
            ("adapter", Ptr),
        ],
        Int,
    ),
    // v14: custom SQLite scalar function registration (Pdo\Sqlite::createFunction). // Same decompose-at-PHP shape as create_collation; `num_args` is the declared arity
    // (-1 = variadic) and `flags` carries the SQLITE_DETERMINISTIC bit. Returns 1 on
    // success, 0 on error.
    (
        "elephc_pdo_create_function",
        &[
            ("conn", Int),
            ("name", Str),
            ("num_args", Int),
            ("flags", Int),
            ("descriptor", Ptr),
            ("adapter", Ptr),
        ],
        Int,
    ),
    // v15: custom SQLite aggregate registration (Pdo\Sqlite::createAggregate). The step
    // and finalize callables are each decomposed into a descriptor pointer + shared
    // codegen adapter address, so this extern takes four plain `ptr` args and never a
    // `callable`. `num_args` is the declared arity (-1 = variadic). Returns 1 on
    // success, 0 on error.
    (
        "elephc_pdo_create_aggregate",
        &[
            ("conn", Int),
            ("name", Str),
            ("num_args", Int),
            ("step_descriptor", Ptr),
            ("step_adapter", Ptr),
            ("final_descriptor", Ptr),
            ("final_adapter", Ptr),
        ],
        Int,
    ),
    // v16: drain one buffered PostgreSQL server NOTICE message
    // (Pdo\Pgsql::setNoticeCallback). Returns the message text, or an empty string
    // when none is pending. The prelude polls this after each exec()/query().
    ("elephc_pdo_get_notice", &[("conn", Int)], Str),
    // v17: a live sqlite3_stmt_readonly() read for a SQLite statement (0 for a
    // non-SQLite or unknown handle). Backs
    // PDOStatement::getAttribute(Pdo\Sqlite::ATTR_READONLY_STATEMENT).
    ("elephc_pdo_stmt_readonly", &[("stmt", Int)], Int),
    // v21: a live sql_mode read for a mysql: connection — is NO_BACKSLASH_ESCAPES
    // active in the current session (1) or not (0)? 0 for a non-MySQL or unknown
    // handle. Backs PDO::quote()'s MySQL branch (P1-f): under that mode backslash
    // is a literal character in a string literal, so the usual
    // backslash-escaping is unsafe (an escaped quote does not actually escape)
    // and must fall back to ''-doubling only, matching mysqlnd's own behavior.
    ("elephc_pdo_no_backslash_escapes", &[("conn", Int)], Int),
    // v59: mysqli-surface helpers over the same MySQL connection. thread_id and
    // param_count come straight from the handshake / prepared statement (no
    // round-trip); real_escape_string is charset-aware (closes the GBK/Big5
    // trailing-byte breakout that pure byte substitution leaves open) and writes
    // the escaped bytes to the shared blob cell (read via blob_data_ptr);
    // sql_has_multiple_statements is the one authoritative multi-statement
    // scanner (with `/*! … */` executable comments treated as live SQL).
    ("elephc_pdo_mysql_thread_id", &[("conn", Int)], Int),
    ("elephc_pdo_mysql_param_count", &[("stmt", Int)], Int),
    ("elephc_pdo_mysql_charset", &[("conn", Int)], Str),
    ("elephc_pdo_sql_has_multiple_statements", &[("conn", Int), ("sql", Str), ("len", Int)], Int),
    ("elephc_pdo_real_escape_string", &[("conn", Int), ("data", Str), ("len", Int)], Int),
    // v60: the rest of the mysqli connection surface over the same client: the
    // last OK packet's info string ($info / mysqli_info()), a real COM_PING, a
    // real COM_CHANGE_USER ($has_db = 0 keeps no database selected), and the
    // server-side id of a native prepare (mysqli_stmt::$id), plus the linked client
    // library's version string with no connection (mysqli_get_client_info()).
    ("elephc_pdo_mysql_info", &[("conn", Int)], Str),
    ("elephc_pdo_mysql_client_info", &[], Str),
    ("elephc_pdo_mysql_ping", &[("conn", Int)], Int),
    ("elephc_pdo_mysql_set_charset", &[("conn", Int), ("name", Str)], Int),
    (
        "elephc_pdo_mysql_change_user",
        &[
            ("conn", Int),
            ("user", Str),
            ("pass", Str),
            ("db", Str),
            ("has_db", Int),
        ],
        Int,
    ),
    ("elephc_pdo_mysql_stmt_id", &[("stmt", Int)], Int),
    // v61: MYSQLI_ASYNC on a worker thread — send returns at once, wait blocks up to
    // $timeout_us microseconds (1 = ready, 0 = timeout, -1 = none in flight), and reap
    // hands back an executed statement holding the buffered result (-1 = query failed).
    // $unbuffered (MYSQLI_USE_RESULT) keeps the worker streaming: ready once the first set's
    // metadata arrived, and the reaped statement reads its rows from the server on demand.
    ("elephc_pdo_mysql_async_send", &[("conn", Int), ("sql", Str), ("unbuffered", Int)], Int),
    ("elephc_pdo_mysql_async_wait", &[("conn", Int), ("timeout_us", Int)], Int),
    ("elephc_pdo_mysql_async_reap", &[("conn", Int)], Int),
    // v62: raw protocol commands and the OK-packet server status flags (patched mysql
    // crate, see third_party/mysql-28.0.4/ELEPHC_PATCH.md).
    ("elephc_pdo_mysql_server_status", &[("conn", Int)], Int),
    ("elephc_pdo_mysql_refresh", &[("conn", Int), ("options", Int)], Int),
    ("elephc_pdo_mysql_dump_debug_info", &[("conn", Int)], Int),
    ("elephc_pdo_mysql_process_kill", &[("conn", Int), ("id", Int)], Int),
    ("elephc_pdo_mysql_init_db", &[("conn", Int), ("schema", Str), ("len", Int)], Int),
    ("elephc_pdo_mysql_io_stat", &[("conn", Int), ("which", Int)], Int),
    ("elephc_pdo_mysql_set_server_option", &[("conn", Int), ("option", Int)], Int),
    ("elephc_pdo_mysql_execute", &[("stmt", Int)], Int),
    ("elephc_pdo_mysql_stmt_reset", &[("stmt", Int)], Int),
    ("elephc_pdo_mysql_stmt_fetch_past_end", &[("stmt", Int)], Int),
    ("elephc_pdo_mysql_send_long_data", &[("stmt", Int), ("index", Int), ("data", Str), ("len", Int)], Int),
    ("elephc_pdo_mysql_more_results", &[("stmt", Int)], Int),
    // MYSQLI_CURSOR_TYPE_READ_ONLY: the cursor type of the next execution, whether the
    // last one opened a server cursor (rows fetched with COM_STMT_FETCH, link free), and
    // one COM_STMT_FETCH of every remaining row for get_result() / store_result().
    ("elephc_pdo_mysql_set_cursor_type", &[("stmt", Int), ("type", Int)], Int),
    ("elephc_pdo_mysql_cursor_open", &[("stmt", Int)], Int),
    // Shuts a busy link's transport down before mysqli closes it (no drain wait).
    ("elephc_pdo_mysql_cancel", &[("conn", Int)], Int),
    ("elephc_pdo_mysql_cursor_fetch_all", &[("stmt", Int)], Int),
    // v22: a live transaction-state read backing PDO::inTransaction() /
    // beginTransaction()'s already-active guard (P1-g). SQLite reads native
    // autocommit; PostgreSQL/MySQL use bridge-maintained state updated after every
    // successful control command. -1 is reserved for an unknown handle.
    ("elephc_pdo_in_transaction", &[("conn", Int)], Int),
    // v31: live MySQL PDO::ATTR_AUTOCOMMIT mutation and state.
    ("elephc_pdo_set_autocommit", &[("conn", Int), ("enabled", Int)], Int),
    ("elephc_pdo_autocommit", &[("conn", Int)], Int),
    // v38: live MySQL column table-prefix configuration.
    ("elephc_pdo_set_fetch_table_names", &[("conn", Int), ("enabled", Int)], Int),
    ("elephc_pdo_fetch_table_names", &[("conn", Int)], Int),
    // v41: MySQL buffered-query default used by subsequently prepared statements.
    ("elephc_pdo_set_buffered_query", &[("conn", Int), ("enabled", Int)], Int),
    ("elephc_pdo_buffered_query", &[("conn", Int)], Int),
    // v42: PostgreSQL connection default and prepare-local ATTR_PREFETCH.
    ("elephc_pdo_set_prefetch", &[("conn", Int), ("enabled", Int)], Int),
    ("elephc_pdo_stmt_set_prefetch", &[("stmt", Int), ("enabled", Int)], Int),
    // v47: PHP 8.5+ maps ATTR_PREFETCH=0 onto lazy simple-query consumption too.
    ("elephc_pdo_stmt_enable_simple_streaming", &[("stmt", Int)], Int),
    // v23: per-column PostgreSQL type metadata for getColumnMeta (P2-k). Both are
    // read off the prepared statement's column descriptors, so they are valid
    // regardless of the current row and describe the DECLARED column type rather
    // than a NULL cell's runtime storage class. native_type is the server's
    // pg_type.typname ("int4"/"bool"/"bytea"/…), empty for a non-pgsql or
    // out-of-range column; type_oid is the PQftype OID (0 for the same cases).
    // The prelude keys the pg branch off a non-zero OID and derives pdo_type from
    // it, mirroring php-src pdo_pgsql's PARAM_* switch. Empty/0 make SQLite and
    // MySQL fall through to the generic storage-class metadata unchanged.
    ("elephc_pdo_column_native_type", &[("stmt", Int), ("i", Int)], Str),
    ("elephc_pdo_column_type_oid", &[("stmt", Int), ("i", Int)], Int),
    // v43: native source-table names for all drivers and MySQL field flags.
    ("elephc_pdo_column_table_name", &[("stmt", Int), ("i", Int)], Str),
    ("elephc_pdo_column_flags", &[("stmt", Int), ("i", Int)], Int),
    // v24: bulk BLOB copy-out (F-QUAL-01). Points at the first byte of the shared
    // whole-BLOB / large-object buffer last filled by blob_read/lob_get, or NULL when
    // that buffer is empty. Same contract as column_data_ptr: valid only until the
    // next call that rewrites the cell, so the prelude copies it immediately with
    // ptr_read_string. Exists so blobStream() copies an N-byte value with ONE FFI call
    // instead of N calls to blob_byte (each of which locks the bridge's handle table).
    ("elephc_pdo_blob_data_ptr", &[], Ptr),
    // v24: sqlite3_extended_result_codes() (F-SQLT-02), backing
    // Pdo\Sqlite::ATTR_EXTENDED_RESULT_CODES (1002). With it on, the driver-specific
    // code in errorInfo[1] is the EXTENDED result code — SQLITE_CONSTRAINT_UNIQUE
    // (2067) rather than the plain SQLITE_CONSTRAINT (19) it degrades to otherwise.
    // Returns 1 on success, 0 for a non-SQLite or unknown handle.
    ("elephc_pdo_set_extended_result_codes", &[("conn", Int), ("on", Int)], Int),
    // v29: PHP 8.5 SQLite transaction-mode and statement-state attributes.
    ("elephc_pdo_set_transaction_mode", &[("conn", Int), ("mode", Int)], Int),
    ("elephc_pdo_transaction_mode", &[("conn", Int)], Int),
    ("elephc_pdo_stmt_busy", &[("stmt", Int)], Int),
    ("elephc_pdo_stmt_explain_mode", &[("stmt", Int)], Int),
    ("elephc_pdo_stmt_set_explain_mode", &[("stmt", Int), ("mode", Int)], Int),
    // v30: PHP 8.5 SQLite authorizer callback registration and nullable reset.
    ("elephc_pdo_set_authorizer", &[("conn", Int), ("descriptor", Ptr), ("adapter", Ptr)], Int),
    ("elephc_pdo_clear_authorizer", &[("conn", Int)], Int),
    // v33: deferred authorizer TypeError/ValueError classification.
    ("elephc_pdo_take_authorizer_error", &[("conn", Int)], Int),
    // v26: the rest of PostgreSQL's per-column metadata, completing getColumnMeta
    // (F-PG-01/F-PG-02). All three are read off the prepared statement's column
    // descriptors, so they describe the DECLARED column and are valid before any row
    // is fetched. Their neutral values for a non-pgsql statement are the SERVER'S OWN
    // neutral answers, not sentinels, which is why the prelude can emit them straight:
    // - table_oid = PQftable(): the OID of the table the column was selected FROM.
    //   0 is InvalidOid — the server's own answer for a column that is NOT a plain
    //   table column (an expression, a literal, an aggregate). php-src emits this key
    //   UNCONDITIONALLY, 0 included, so the prelude must too.
    // - len = PQfsize(): the type's BYTE WIDTH when it is fixed (int4 -> 4,
    //   timestamp -> 8, uuid -> 16), and -1 for a VARLENA (text/varchar/numeric/bytea/
    //   json/arrays). A VARCHAR(20) therefore reports len -1, NOT 20 — its declared 20
    //   surfaces through precision instead. That is real PDO, not an approximation.
    // - precision = PQfmod(): the RAW atttypmod, undecoded, exactly as php-src stores
    //   it — VARCHAR(20) is 24 (20 + VARHDRSZ), NUMERIC(10,2) is 655366
    //   (((10 << 16) | 2) + 4). Decoding it here would be a divergence dressed up as an
    //   improvement.
    // v26 ALSO widens elephc_pdo_column_native_type (declared with the v23 pair above)
    // to mysql: statements, which now report MySQL's own wire-type names ("LONG",
    // "VAR_STRING", "NEWDECIMAL", "BLOB", …) per php-src's type_to_name_native.
    ("elephc_pdo_column_table_oid", &[("stmt", Int), ("i", Int)], Int),
    ("elephc_pdo_column_len", &[("stmt", Int), ("i", Int)], Int),
    ("elephc_pdo_column_precision", &[("stmt", Int), ("i", Int)], Int),
    // v49: the remaining PDO_DBLIB `getColumnMeta()` descriptor fields.
    ("elephc_pdo_dblib_column_native_type_id", &[("stmt", Int), ("i", Int)], Int),
    ("elephc_pdo_dblib_column_user_type_id", &[("stmt", Int), ("i", Int)], Int),
    ("elephc_pdo_dblib_column_scale", &[("stmt", Int), ("i", Int)], Int),
    ("elephc_pdo_dblib_column_source", &[("stmt", Int), ("i", Int)], Str),
];

/// Builds one extern declaration per bridge symbol.
pub(super) fn declarations() -> Program {
    prelude_declarations(SourceMode::Internal, || {
        SYMBOLS
            .iter()
            .map(|(name, params, result)| {
                params
                    .iter()
                    .fold(extern_fn(name, "elephc_pdo"), |symbol, (param, c_type)| {
                        symbol.param(param, c_type.clone())
                    })
                    .returns(result.clone())
                    .build()
            })
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The built declarations are the parse of the PHP reference.
    #[test]
    fn built_declarations_match_the_php_reference() {
        crate::synthetic_class::oracle::assert_matches_php(
            &declarations(),
            include_str!("../../tests/fixtures/preludes/pdo_bridge_externs.php"),
            SourceMode::Internal,
        );
    }
}
