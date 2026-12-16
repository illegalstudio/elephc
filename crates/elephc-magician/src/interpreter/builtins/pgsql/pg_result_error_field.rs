//! Purpose:
//! Binds pg_result_error_field to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_result_error_field", area: Pgsql, direct: HostPrelude, values: HostPrelude }
