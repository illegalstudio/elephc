//! Purpose:
//! Binds pg_connect_poll to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_connect_poll", area: Pgsql, direct: HostPrelude, values: HostPrelude }
