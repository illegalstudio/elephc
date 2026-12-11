//! Purpose:
//! Binds `mb_convert_case` to the shared mbstring engine and neutral PHP contract.
//!
//! Called from:
//! - The compiler builtin registry.
//!
//! Key details:
//! - Encoding, Unicode, state, and errors belong to the optional shared engine.
//! - A UTF-8 or default-encoding call requires the bridge only for extension identity; EIR
//!   feature discovery enables the bridge runtime when the call cannot use the native case
//!   helpers.

builtin! {
    contract: "mb_convert_case",
    check: crate::builtins::mbstring::check,
    lazy_check: true,
    semantics: crate::builtins::semantics::runtime_fn_semantics(crate::ir::RuntimeFnId::MbConvertCase),
    requirements: crate::builtins::requirements::mb_convert_case_requirements,
}
