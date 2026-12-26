//! Purpose:
//! Compares evaluated operands with PHP's object-against-string conversion applied first.
//!
//! Called from:
//! - `eval_binary_result()`, `switch` matching, array searches, value sorts, and the
//!   `min()`/`max()`/`clamp()` selectors.
//!
//! Key details:
//! - An object with `__toString()` beside a string is converted here, inside the interpreter,
//!   so a throwing method becomes an ordinary `EvalStatus` instead of unwinding through the
//!   generated comparison wrapper.
//! - Internal value classes keep their own comparison handler, which runs before conversion.

use super::*;
use crate::interpreter::runtime_ops::object_operators;

/// Applies a comparison operator to borrowed operands and returns its owned result cell.
///
/// Strict operators never convert. An object without `__toString()` stays an object, which
/// the runtime comparison ranks above the string.
pub(in crate::interpreter) fn eval_comparison_result(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if matches!(op, EvalBinOp::StrictEq | EvalBinOp::StrictNotEq) {
        return values.compare(op, left, right);
    }
    let object_on_left = match (values.type_tag(left)?, values.type_tag(right)?) {
        (EVAL_TAG_OBJECT, EVAL_TAG_STRING) => true,
        (EVAL_TAG_STRING, EVAL_TAG_OBJECT) => false,
        _ => return raw_comparison(op, left, right, values),
    };
    if let Some(result) = object_operators::comparison(values, op, left, right)? {
        return Ok(result);
    }
    let (object, string) = if object_on_left { (left, right) } else { (right, left) };
    if !eval_object_has_to_string(object, context, values)? {
        return raw_comparison(op, left, right, values);
    }
    // The method can overwrite the variable that lent either operand, so both stay owned here.
    let object = values.retain(object)?;
    let string = match values.retain(string) {
        Ok(string) => string,
        Err(status) => {
            let _ = eval_release_value(context, values, object);
            return Err(status);
        }
    };
    let result = eval_string_context_value(object, context, values).and_then(|converted| {
        let result = if object_on_left {
            raw_comparison(op, converted, string, values)
        } else {
            raw_comparison(op, string, converted, values)
        };
        finish_eval_argument_values(result, [converted], context, values)
    });
    finish_eval_argument_values(result, [string, object], context, values)
}

/// Dispatches to the runtime comparison or spaceship hook without object conversion.
fn raw_comparison(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if matches!(op, EvalBinOp::Spaceship) {
        values.spaceship(left, right)
    } else {
        values.compare(op, left, right)
    }
}
