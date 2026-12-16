//! Purpose:
//! Binds pg_version to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_version", area: Pgsql, direct: HostPrelude, values: HostPrelude }
