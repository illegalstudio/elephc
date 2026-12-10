//! Purpose:
//! Home of the PHP `convert_uudecode` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `__rt_convert_uudecode` reports invalid data through a status; the backend raises the
//!   warning at the call site and returns `false`.

builtin! {
    contract: "convert_uudecode",
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ConvertUudecode,
    ),
}
