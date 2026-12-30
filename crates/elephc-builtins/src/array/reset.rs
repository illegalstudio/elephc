//! Purpose:
//! Home of the PHP `reset` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Returns `false` for an empty array, which also leaves the pointer invalid.
//! - The receiver's internal pointer lives in a compiler-allocated cursor slot beside the
//!   array local, so the argument must be a plain variable. Both that rule and the
//!   argument-type rule are shared with the other five pointer builtins in
//!   `crate::array::internal_pointer`.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "reset",
    check: check,
    semantics: crate::semantics::array_pointer_semantics(
        crate::semantics::ArrayPointerOp::Reset,
        elephc_ir::RuntimeFnId::ArrayPtrSeek,
    ),
}

/// Validates the receiver shape and type for `reset()` and returns `Mixed`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    super::internal_pointer::check_array_pointer_call(cx, "reset")
}
