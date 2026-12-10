//! Purpose:
//! Binds pg_convert to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_convert", area: Pgsql, direct: HostPrelude, values: HostPrelude }
