//! Purpose:
//! Binds pg_fetch_result to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_fetch_result", area: Pgsql, direct: HostPrelude, values: HostPrelude }
