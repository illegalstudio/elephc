//! Purpose:
//! Home of the PHP `socket_set_blocking` builtin: the registry-visible alias of `stream_set_blocking`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `socket_set_blocking` shares `stream_set_blocking`'s checker and typed runtime target (`RuntimeFnId::StreamSetBlocking`),
//!   so the registry's alias arity gate requires the two declarations to agree.

builtin! {
    contract: "socket_set_blocking",
    check: super::stream_set_blocking::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::StreamSetBlocking,
    ),
}
