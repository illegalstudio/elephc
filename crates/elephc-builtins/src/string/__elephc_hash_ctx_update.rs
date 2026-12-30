//! Purpose:
//! Home of the internal `__elephc_hash_ctx_update` builtin: the raw incremental-hash
//! update that the compiler-injected hash prelude wraps as PHP's `hash_update()`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//! - The elephc-PHP body of `hash_update()` in `elephc_preludes::hash_prelude`.
//!
//! Key details:
//! - See `__elephc_hash_ctx_init` for why the hash-context builtins are internal.
//! - `$context` is the opaque Mixed cell held in `HashContext::$__elephc_ctx`, never a
//!   user-visible value. The runtime helper rejects an already-finalized context with
//!   PHP's exact `\TypeError`, so that guard survives the object migration untouched.
//! - Arity (exactly 2 args) is validated by the registry's `check_arity` before the hook fires.

builtin! {
    contract: "__elephc_hash_ctx_update",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::HashUpdate,
    ),
}
