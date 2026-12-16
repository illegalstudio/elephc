//! Purpose:
//! Binds pg_unescape_bytea to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_unescape_bytea", area: Pgsql, direct: HostPrelude, values: HostPrelude }
