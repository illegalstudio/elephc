//! Purpose:
//! Home of the PHP `set_file_buffer` builtin: the registry-visible alias of `stream_set_write_buffer`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - `set_file_buffer` shares `stream_set_write_buffer`'s typed runtime target (`RuntimeFnId::StreamSetWriteBuffer`),
//!   so the registry's alias arity gate requires the two declarations to agree.

builtin! {
    contract: "set_file_buffer",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::StreamSetWriteBuffer,
    ),
}
