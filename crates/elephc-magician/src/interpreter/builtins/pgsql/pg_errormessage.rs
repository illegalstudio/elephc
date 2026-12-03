//! Purpose:
//! Binds pg_errormessage to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_errormessage", area: Pgsql, direct: HostPrelude, values: HostPrelude }
