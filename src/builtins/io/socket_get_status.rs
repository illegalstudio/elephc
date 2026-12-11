//! Purpose:
//! Home of the PHP `socket_get_status` builtin: the registry-visible alias of `stream_get_meta_data`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `socket_get_status` shares `stream_get_meta_data`'s checker and typed runtime target (`RuntimeFnId::StreamGetMetaData`),
//!   so the registry's alias arity gate requires the two declarations to agree.

builtin! {
    contract: "socket_get_status",
    check: super::stream_get_meta_data::check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::StreamGetMetaData,
    ),
}
