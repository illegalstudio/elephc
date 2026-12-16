//! Purpose:
//! Binds pg_send_prepare to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_send_prepare", area: Pgsql, direct: HostPrelude, values: HostPrelude }
