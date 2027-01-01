//! Purpose:
//! Eval registry entry and implementation for `is_object`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - The predicate reads the runtime tag directly and returns a PHP boolean.

use super::super::super::*;

eval_builtin! {
    contract: "is_object",
    area: Types,
    direct: IsObject,
    values: IsObject,
}

/// Evaluates PHP `is_object()` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_is_object(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [value] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let value = eval_expr(value, context, scope, values)?;
    eval_is_object_result(value, values)
}

/// Applies PHP `is_object()` to one already evaluated value.
pub(in crate::interpreter) fn eval_is_object_result(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(value)?;
    // A compiled closure arrives as a callable descriptor; only a real Closure has a handle.
    let closure = tag == EVAL_TAG_CALLABLE && values.php_object_handle(value).is_ok();
    values.bool_value(tag == EVAL_TAG_OBJECT || closure)
}
