//! Purpose:
//! Home of the PHP `vprintf` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - Accepts a required `format` string and a `values` array.


builtin! {
    contract: "vprintf",
    semantics: crate::semantics::with_argument_lowering(
        crate::semantics::runtime_fn_semantics(
            elephc_ir::RuntimeFnId::Vprintf,
        ),
        crate::semantics::BuiltinArgumentLowering::BareArrayValues {
            arg: 1,
            sole: false,
        },
    ),
}
