//! Purpose:
//! Binds pg_lo_unlink to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_lo_unlink", area: Pgsql, direct: HostPrelude, values: HostPrelude }
