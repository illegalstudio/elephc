//! Purpose:
//! Home of the PHP `ob_implicit_flush` builtin: its declaration and semantic metadata.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - The stored flag is semantically inert in elephc: terminal writes are
//!   unbuffered syscalls, so implicit flushing is always effectively on.
//! - Returns `true` like PHP 8.


builtin! {
    contract: "ob_implicit_flush",
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ObImplicitFlush,
    ),
}
