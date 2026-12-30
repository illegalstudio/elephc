//! Purpose:
//! Home of the PHP `pos` builtin: the registry-visible alias of `current`.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through
//!   `crate::registry`.
//!
//! Key details:
//! - `pos` shares `current`'s hidden-cursor lowering (`ArrayPointerOp::Current`), so it reads
//!   the same per-variable pointer slot and never moves it.

builtin! {
    contract: "pos",
    check: check,
    semantics: crate::semantics::array_pointer_semantics(
        crate::semantics::ArrayPointerOp::Current,
        elephc_ir::RuntimeFnId::ArrayPtrValue,
    ),
}

/// Validates the receiver exactly as `current()` does, naming `pos` in diagnostics.
fn check(
    cx: &mut crate::spec::BuiltinCheckCtx,
) -> Result<elephc_core::value_model::PhpType, elephc_core::errors::CompileError> {
    super::internal_pointer::check_array_pointer_call(cx, "pos")
}
