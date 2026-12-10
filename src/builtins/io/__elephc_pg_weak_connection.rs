//! Purpose:
//! Declares the private lookup used to reuse a live PostgreSQL connection.
//!
//! Called from:
//! - The connection factory in the pgsql prelude.
//!
//! Key details:
//! - The lookup preserves PHP-visible object IDs without retaining closed connections.
builtin! {
    contract: "__elephc_pg_weak_connection",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::ElephcPgWeakConnection),
}
