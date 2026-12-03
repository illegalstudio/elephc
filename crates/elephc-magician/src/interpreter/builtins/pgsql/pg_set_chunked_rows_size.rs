//! Purpose:
//! Binds pg_set_chunked_rows_size to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_set_chunked_rows_size", area: Pgsql, direct: HostPrelude, values: HostPrelude }
