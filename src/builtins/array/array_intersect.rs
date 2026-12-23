//! Purpose:
//! Home of the PHP `array_intersect` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - The PHP golden signature is `variadic(&["array"], "arrays")` (one regular `array`
//!   param plus a variadic `arrays`). The legacy CHECK arm required exactly 2 arguments,
//!   so `min_args: 2, max_args: 2` reproduce that enforcement in `check_arity` only;
//!   `function_sig` and the parity gate keep the variadic shape from the golden.
//! - `check` reproduces the legacy rule: the first argument must be an indexed or
//!   associative array, and the result preserves that first-operand type. A check hook
//!   is required because the return type depends on the inferred first-argument type.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "array_intersect",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::ArrayIntersect,
    ),
}

/// Validates the first argument is an array and returns its (preserved) type.
///
/// Arity (exactly 2 args) is pre-validated by `check_arity`. The first argument is
/// re-inferred here to drive the return type; the registry already inferred every
/// argument once for side effects. The result preserves the first-operand array shape.
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let ty1 = cx.checker.infer_type(&cx.args[0], cx.env)?;
    if ty1.is_php_array() {
        return Ok(crate::builtins::array::boxed_first_operand_result());
    }
    match ty1.codegen_repr() {
        // `array_intersect` preserves the first array's keys, and an indexed source can
        // select a non-prefix subset. The result is therefore an integer-keyed hash, not a
        // dense packed array: `[10,20,30] ∩ [30]` keeps key 2.
        PhpType::Array(value) => Ok(PhpType::AssocArray {
            key: Box::new(PhpType::Int),
            value,
        }),
        PhpType::AssocArray { .. } => Ok(ty1),
        _ => Err(CompileError::new(
            cx.span,
            &format!("{}() first argument must be array", cx.name),
        )),
    }
}
