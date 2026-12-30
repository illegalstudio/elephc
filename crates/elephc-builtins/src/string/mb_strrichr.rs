//! Purpose:
//! Binds `mb_strrichr` to the shared mbstring engine and neutral PHP contract.
//!
//! Called from:
//! - The compiler builtin registry.
//!
//! Key details:
//! - Encoding, Unicode, state, and errors belong to the optional shared engine.

builtin! {
    contract: "mb_strrichr",
    check: crate::mbstring::check,
    lazy_check: true,
    semantics: crate::semantics::runtime_fn_semantics(elephc_ir::RuntimeFnId::MbStrrichr),
}
