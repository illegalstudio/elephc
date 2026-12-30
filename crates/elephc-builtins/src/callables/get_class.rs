//! Purpose:
//! Home of the PHP `get_class` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - No check hook: the registry common path infers the optional argument and
//!   returns the declared `Str` type.


builtin! {
    contract: "get_class",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::GetClass,
    ),
}
