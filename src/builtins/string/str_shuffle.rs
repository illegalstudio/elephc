//! Purpose:
//! Home of the PHP `str_shuffle` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_str_shuffle` draws from the global Mt19937 state, so `mt_srand()` makes the
//!   permutation reproducible and equal to PHP's.

builtin! {
    contract: "str_shuffle",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::StrShuffle,
    ),
}
