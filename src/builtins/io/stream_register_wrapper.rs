//! Purpose:
//! Home of the PHP `stream_register_wrapper` builtin: the registry-visible alias of `stream_wrapper_register`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `stream_register_wrapper` shares `stream_wrapper_register`'s checker and typed runtime target (`RuntimeFnId::StreamWrapperRegister`),
//!   so the registry's alias arity gate requires the two declarations to agree.

builtin! {
    contract: "stream_register_wrapper",
    check: super::stream_wrapper_register::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::StreamWrapperRegister,
    ),
}
