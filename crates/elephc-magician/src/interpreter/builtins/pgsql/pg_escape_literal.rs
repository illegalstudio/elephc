//! Purpose:
//! Binds pg_escape_literal to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_escape_literal", area: Pgsql, direct: HostPrelude, values: HostPrelude }
