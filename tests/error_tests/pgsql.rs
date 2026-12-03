//! Purpose:
//! Checks the PostgreSQL call signatures before linking libpq.
//!
//! Called from:
//! - The integration test harness through the error_tests module.
//!
//! Key details:
//! - These cases exercise the compiler without a running PostgreSQL server.

use super::check_source;

/// Verify that ordinary and case-insensitive calls reach the pgsql signature checker.
#[test]
fn pgsql_rejects_invalid_arguments() {
    for (source, name) in [
        ("<?php PG_CONNECT();", "pg_connect"),
        ("<?php pg_num_rows();", "pg_num_rows"),
        ("<?php pg_unescape_bytea('x', 'y');", "pg_unescape_bytea"),
    ] {
        let error = check_source(source).expect_err("pgsql must diagnose invalid arguments");
        assert!(error.to_ascii_lowercase().contains(name), "{error}");
        assert!(!error.contains("Undefined function"), "{error}");
    }
}

/// A direct construction is parsed and lowered so the PHP program can catch its Error.
#[test]
fn pgsql_direct_construction_reaches_runtime() {
    check_source(r"<?php try { new PgSql\Connection(); } catch (Error $error) { echo $error->getMessage(); }")
        .expect("the handle constructor reports a catchable Error");
}
