//! Purpose:
//! Binds pg_parameter_status to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_parameter_status", area: Pgsql, direct: HostPrelude, values: HostPrelude }
