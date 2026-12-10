//! Purpose:
//! Binds pg_consume_input to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_consume_input", area: Pgsql, direct: HostPrelude, values: HostPrelude }
