//! Purpose:
//! Home of the PHP `array_key_first` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::registry`.
//!
//! Key details:
//! - `check` validates that the argument is an array (or Mixed) and returns `Mixed`.

use crate::spec::BuiltinCheckCtx;
use elephc_core::errors::CompileError;
use elephc_core::value_model::PhpType;

builtin! {
    contract: "array_key_first",
    check: check,
    semantics: crate::semantics::runtime_fn_semantics(
        elephc_ir::RuntimeFnId::ArrayKeyFirst,
    ),
}

/// Validates that the argument is an array or Mixed and returns `Mixed`.
///
/// The registry's `check_arity` handles arity enforcement (exactly 1 argument).
/// Mixed is permitted because heterogeneous arrays are represented as Mixed at compile time.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ty = cx.checker.infer_type(&cx.args[0], cx.env)?;
    if !ty.is_php_array()
        && !matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed)
    {
        return Err(CompileError::new(
            cx.span,
            "array_key_first() argument must be array",
        ));
    }
    Ok(PhpType::Mixed)
}
