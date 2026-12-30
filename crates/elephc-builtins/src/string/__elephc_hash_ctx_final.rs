//! Purpose:
//! Home of the internal `__elephc_hash_ctx_final` builtin: the raw incremental-hash
//! finalization that the compiler-injected hash prelude wraps as PHP's `hash_final()`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//! - The elephc-PHP body of `hash_final()` in `elephc_preludes::hash_prelude`.
//!
//! Key details:
//! - See `__elephc_hash_ctx_init` for why the hash-context builtins are internal.
//! - `$binary` selects raw digest bytes over lowercase hex, exactly as PHP's `hash_final()`.
//! - The runtime helper rejects an already-finalized context with PHP's exact `\TypeError`
//!   *before* touching the context, so a rejected call has no side effect.
//! - Arity (1–2 args) is validated by the registry's `check_arity` before the hook fires.


builtin! {
    contract: "__elephc_hash_ctx_final",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::HashFinal,
    ),
}
