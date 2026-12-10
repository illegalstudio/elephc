//! Purpose:
//! Binds pg_fetch_object to its compiled PostgreSQL declaration.
//!
//! Called from:
//! - The Magician builtin registry.
//!
//! Key details:
//! - The host owns the result cursor. For eval-declared row classes the native
//!   argument binder invokes `statements::pgsql_hydration` before entering the host declaration.

eval_builtin! { contract: "pg_fetch_object", area: Pgsql, direct: HostPrelude, values: HostPrelude }
