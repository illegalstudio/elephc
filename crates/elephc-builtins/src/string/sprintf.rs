//! Purpose:
//! Home of the PHP `sprintf` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - Accepts a required `format` string plus a variadic `values` list.


builtin! {
    contract: "sprintf",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::Sprintf,
    ),
}
