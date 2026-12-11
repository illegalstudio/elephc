//! Purpose:
//! Home of the PHP `metaphone` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_metaphone` is php-src's `metaphone()`; the backend raises the `ValueError` for a
//!   negative `$max_phonemes` before calling it.

builtin! {
    contract: "metaphone",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Metaphone,
    ),
}
