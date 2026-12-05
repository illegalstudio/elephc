//! Purpose:
//! Binds pg_lo_truncate to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_lo_truncate", area: Pgsql, direct: HostPrelude, values: HostPrelude }
