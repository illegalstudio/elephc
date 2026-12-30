//! Purpose:
//! Home of the PHP `is_infinite` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Pure-data builtin with no check hook; arity and arg inference are handled by the registry common path.
//! - The parameter is named `num` (matching the PHP golden signature), not `value`.


builtin! {
    contract: "is_infinite",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::IsInfinite,
    ),
}
