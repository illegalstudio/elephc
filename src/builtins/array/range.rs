//! Purpose:
//! Home of the PHP `range` builtin: its single-source registry declaration and semantic target.
//!
//! Called from:
//! - Checker, EIR, optimizer, ownership, and callable consumers through `crate::builtins::registry`.
//!
//! Key details:
//! - PHP's signature is `range($start, $end, int|float $step = 1)`; `step` works positionally and
//!   as a named argument.
//! - `check` infers every argument and returns `Array(Int)` for an integer `$step`, or
//!   `Array(Mixed)` when the `$step` may coerce to a float at runtime (float/string/mixed
//!   step), because PHP then produces float elements (#3138).
//! - The three `ValueError`s php-src raises for a bad `$step` (zero, negative on an increasing
//!   range, wider than the spanned interval) are runtime guards emitted by `lower_range`, because
//!   the endpoints and the step can all be runtime values.

use crate::builtins::spec::BuiltinCheckCtx;
use crate::errors::CompileError;
use crate::types::PhpType;

builtin! {
    contract: "range",
    check: check,
    semantics: crate::builtins::semantics::runtime_fn_semantics(
        crate::ir::RuntimeFnId::Range,
    ),
}

/// Infers every argument and returns the array type matching the `$step` type.
///
/// The registry's `check_arity` handles arity enforcement (2 or 3 arguments).
/// All arguments are inferred for side-effect tracking. An absent or integer `$step`
/// yields an indexed integer array, matching the runtime emitter's output shape.
/// A `float`, `string`, `mixed`, or union `$step` may coerce to a float at runtime,
/// in which case PHP produces float elements, so the result widens to
/// `Array(Mixed)` whose elements are boxed per value (#3138).
fn check(cx: &mut BuiltinCheckCtx) -> Result<PhpType, CompileError> {
    let mut step_ty = None;
    for (index, arg) in cx.args.iter().enumerate() {
        let ty = cx.checker.infer_type(arg, cx.env)?;
        if index == 2 {
            step_ty = Some(ty);
        }
    }
    let may_be_float = matches!(
        step_ty,
        Some(PhpType::Float)
            | Some(PhpType::Str)
            | Some(PhpType::Mixed)
            | Some(PhpType::Union(_))
            | Some(PhpType::TaggedScalar)
    );
    Ok(PhpType::Array(Box::new(if may_be_float {
        PhpType::Mixed
    } else {
        PhpType::Int
    })))
}
