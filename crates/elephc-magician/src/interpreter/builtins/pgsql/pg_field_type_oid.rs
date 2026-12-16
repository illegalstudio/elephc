//! Purpose:
//! Binds pg_field_type_oid to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The compiled host owns the database handles.

eval_builtin! { contract: "pg_field_type_oid", area: Pgsql, direct: HostPrelude, values: HostPrelude }
