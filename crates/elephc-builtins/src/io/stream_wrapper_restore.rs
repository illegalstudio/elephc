//! Purpose:
//! Home of the PHP `stream_wrapper_restore` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - No check hook: the common registry path infers the protocol argument and returns `Bool`.


builtin! {
    contract: "stream_wrapper_restore",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::StreamWrapperRestore,
    ),
}
