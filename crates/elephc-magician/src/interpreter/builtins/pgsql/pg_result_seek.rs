//! Purpose:
//! Binds pg_result_seek to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_result_seek", area: Pgsql, direct: HostPrelude, values: HostPrelude }
