//! Purpose:
//! Home of the PHP `pos` builtin: the registry-visible alias of `current`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::builtins::registry`.
//!
//! Key details:
//! - `pos` shares `current`'s hidden-cursor lowering (`ArrayPointerOp::Current`), so it reads
//!   the same per-variable pointer slot and never moves it.

builtin! {
    contract: "pos",
    check: check,
    semantics: crate::builtins::semantics::array_pointer_semantics(
        crate::builtins::semantics::ArrayPointerOp::Current,
        crate::ir::RuntimeFnId::ArrayPtrValue,
    ),
}

/// Validates the receiver exactly as `current()` does, naming `pos` in diagnostics.
fn check(
    cx: &mut crate::builtins::spec::BuiltinCheckCtx,
) -> Result<crate::types::PhpType, crate::errors::CompileError> {
    super::internal_pointer::check_array_pointer_call(cx, "pos")
}
