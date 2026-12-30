//! Purpose:
//! Declares PHP `bcceil()` and its shared BCMath runtime contract.
//!
//! Called from:
//! - The builtin registry for checker, EIR, optimizer, callable, and documentation consumers.
//!
//! Key details:
//! - The result is a freshly allocated scale-zero decimal string.

builtin! {
    contract: "bcceil",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::BcCeil,
    ),
}
