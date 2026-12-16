//! Purpose:
//! Binds pg_put_copy_data to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_put_copy_data", area: Pgsql, direct: HostPrelude, values: HostPrelude }
