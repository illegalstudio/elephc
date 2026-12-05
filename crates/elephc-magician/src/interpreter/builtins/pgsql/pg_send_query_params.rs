//! Purpose:
//! Binds pg_send_query_params to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_send_query_params", area: Pgsql, direct: HostPrelude, values: HostPrelude }
