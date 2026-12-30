//! Purpose:
//! Home of the PHP `ob_end_flush` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Flushes the top buffer to the parent sink, then pops the stack.
//! - Pure-data builtin: returns `Bool` (`false` when no output buffer is active).


builtin! {
    contract: "ob_end_flush",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ObEndFlush,
    ),
}
