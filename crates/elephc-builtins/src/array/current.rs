//! Purpose:
//! Home of the PHP `current` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Returns `false` once the internal pointer has run past either end of the array.
//! - The receiver's internal pointer lives in a compiler-allocated cursor slot beside the
//!   array local, so the argument must be a plain variable. Both that rule and the
//!   argument-type rule are shared with the other five pointer builtins in
//!   `crate::array::internal_pointer`.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "current",
    check: check,
    semantics: crate::semantics::array_pointer_semantics(
        crate::semantics::ArrayPointerOp::Current,
        elephc_ir::RuntimeFnId::ArrayPtrValue,
    ),
}

/// Validates the receiver shape and type for `current()` and returns `Mixed`.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    super::internal_pointer::check_array_pointer_call(cx, "current")
}
