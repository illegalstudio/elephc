//! Purpose:
//! Forwards PostgreSQL row hydration to the interpreter that owns an eval-defined class.
//!
//! Called from:
//! - The pg_fetch_object adapter when a class is missing from the compiled class table.
//!
//! Key details:
//! - Ordinary compiled programs require only the PostgreSQL bridge.

builtin! {
    contract: "__elephc_pg_runtime_fetch",
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::ElephcPgRuntimeFetch),
}
