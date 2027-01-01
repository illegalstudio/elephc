//! Purpose:
//! Evaluates the write expressions lowered to statements over hidden locals, and the
//! element fetch of destructuring.
//!
//! Called from:
//! - Expression dispatch for `EvalExpr::Sequence` and `EvalExpr::ListElement`.
//!
//! Key details:
//! - The result is owned before the hidden locals are released, on success and on failure.
//! - Destructuring a source that is neither an array nor `ArrayAccess` yields null without
//!   a diagnostic, unlike a `[]` read of the same value.

use super::*;

/// Runs the statements, takes the result, then releases every hidden local.
pub(super) fn eval_sequence(
    body: &[EvalStmt], result: &EvalExpr, temps: &[String], context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut outcome = execute_statements(body, context, scope, values).and_then(|control| match control {
        EvalControl::None => eval_owned_expr(result, context, scope, values),
        EvalControl::Throw(thrown) => {
            context.set_pending_throw(thrown);
            Err(EvalStatus::UncaughtThrowable)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    });
    for name in temps.iter().rev() {
        let Some(cell) = unset_scope_cell(context, scope, name.clone()) else { continue };
        if let Err(status) = eval_release_value(context, values, cell) {
            if let Ok(value) = outcome {
                let _ = eval_release_value(context, values, value);
                outcome = Err(status);
            }
        }
    }
    outcome
}

/// Fetches one destructured element with PHP's rules for the kind of the source.
pub(super) fn eval_list_element(
    source: &EvalExpr, key: &EvalExpr, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_operands(&[source, key], context, scope, values, |operands, context, _, values| {
        let result = match values.type_tag(operands[0])? {
            EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => {
                eval_report_float_key(operands[1], values)?;
                eval_array_read_result(operands[0], operands[1], context, values)?
            }
            EVAL_TAG_OBJECT => {
                if !eval_array_access_object_matches(operands[0], context, values)? {
                    let class = eval_dynamic_class_name(operands[0], context, values)?;
                    let message = format!("Cannot use object of type {class} as array");
                    return throwables::eval_throw_error(&message, context, values);
                }
                eval_array_get_result(operands[0], operands[1], context, values)?
            }
            _ => values.null()?,
        };
        if result.is_borrowed() { values.retain(result) } else { Ok(result) }
    })
}

/// Returns the value of a property assignment expression: PHP yields what the typed property
/// now holds, and the assigned value for every other property.
pub(in crate::interpreter) fn eval_assigned_value(
    target: &EvalExpr, value: &EvalExpr, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (object, name) = match target {
        EvalExpr::AtLine { value: target, .. } => {
            return eval_assigned_value(target, value, context, scope, values);
        }
        EvalExpr::PropertyGet { object, property } => (object, property.clone()),
        EvalExpr::DynamicPropertyGet { object, property } => {
            (object, eval_dynamic_member_name(property, context, scope, values)?)
        }
        // A static property has no accessor, so reading it back is the stored value.
        _ => return eval_expr(target, context, scope, values),
    };
    let receiver = eval_owned_expr(object, context, scope, values)?;
    let typed = crate::interpreter::statements::stored_typed_property(receiver, &name, context, values);
    let released = eval_release_value(context, values, receiver);
    let typed = typed?;
    released?;
    eval_expr(if typed { target } else { value }, context, scope, values)
}

/// Reads a property only `__get()` provides into the hidden local `local` and reports whether
/// it did, so an element update works on that copy instead of the property.
pub(in crate::interpreter) fn eval_overloaded_container(
    object: &EvalExpr, property: &EvalExpr, local: &str, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let name = eval_dynamic_member_name(property, context, scope, values)?;
    let receiver = eval_owned_expr(object, context, scope, values)?;
    let value = crate::interpreter::statements::overloaded_value(receiver, &name, context, values);
    let released = eval_release_value(context, values, receiver);
    let value = value?;
    released?;
    let Some(value) = value else { return values.bool_value(false); };
    // The getter's array may be the object's own storage; the update gets a value copy.
    let value = if matches!(values.type_tag(value)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        let copy = values.array_clone_shallow(value)?;
        context.clone_array_element_aliases(value, copy, None);
        eval_release_value(context, values, value)?;
        copy
    } else {
        value
    };
    for replaced in set_scope_cell(context, scope, local.to_string(), value, ScopeCellOwnership::Owned, values)? {
        values.release(replaced)?;
    }
    values.bool_value(true)
}
