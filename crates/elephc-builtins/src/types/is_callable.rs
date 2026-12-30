//! Purpose:
//! Home of the PHP `is_callable` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Pure-data builtin with no check hook; arity and arg inference are handled by the registry common path.


builtin! {
    contract: "is_callable",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::IsCallable,
    ),
}
