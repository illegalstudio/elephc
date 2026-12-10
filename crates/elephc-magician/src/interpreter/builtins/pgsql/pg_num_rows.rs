//! Purpose:
//! Binds pg_num_rows to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_num_rows", area: Pgsql, direct: HostPrelude, values: HostPrelude }
