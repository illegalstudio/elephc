//! Purpose:
//! Binds pg_set_error_context_visibility to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_set_error_context_visibility", area: Pgsql, direct: HostPrelude, values: HostPrelude }
