//! Purpose:
//! Home of the PHP `array_find` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - Packed and associative arrays share runtime value/key iteration and callback validation.
//! - The shared checker preserves declared callback types when array elements are unknown.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "array_find",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ArrayFind,
    ),
}

/// Validates the array and keyed predicate, retaining the builtin's declared result type.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    super::predicate::check(cx)?;
    Ok(PhpType::Mixed)
}
