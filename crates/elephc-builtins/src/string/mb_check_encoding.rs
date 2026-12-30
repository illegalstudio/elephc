//! Purpose:
//! Binds `mb_check_encoding` to the shared mbstring engine and neutral PHP contract.
//!
//! Called from:
//! - The compiler builtin registry.
//!
//! Key details:
//! - Encoding semantics and argument defaults remain in the shared engine and contract.
//! - A literal UTF-8 check requires the bridge only for extension identity; EIR feature
//!   discovery enables the bridge runtime when the call cannot use the native validator.

builtin! {
    contract: "mb_check_encoding",
    check: crate::mbstring::check,
    lazy_check: true,
    semantics: crate::semantics::runtime_fn_semantics(elephc_ir::RuntimeFnId::MbCheckEncoding),
    requirements: crate::requirements::mb_check_encoding_requirements,
}
