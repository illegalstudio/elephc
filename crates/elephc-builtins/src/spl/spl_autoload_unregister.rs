//! Purpose:
//! Home of the PHP `spl_autoload_unregister` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - The AOT stub accepts exactly one callable argument and returns `true`.


builtin! {
    contract: "spl_autoload_unregister",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::SplAutoloadUnregister,
    ),
}
