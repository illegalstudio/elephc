//! Purpose:
//! Binds pg_connection_reset to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_connection_reset", area: Pgsql, direct: HostPrelude, values: HostPrelude }
