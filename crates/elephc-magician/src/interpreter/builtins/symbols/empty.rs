//! Purpose:
//! Eval registry entry and implementation for `empty`.
//!
//! Called from:
//! - `crate::interpreter::builtins::symbols`.
//!
//! Key details:
//! - Direct calls stay source-sensitive so missing variables are not evaluated normally.

eval_builtin! {
    contract: "empty",
    area: Symbols,
    direct: Symbols,
    values: Symbols,
}

use super::super::super::*;

mod nullsafe;

/// Evaluates PHP's `empty(...)` language construct over eval-visible values.
pub(in crate::interpreter) fn eval_empty_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_empty(args, context, scope, values)
}

/// Evaluates callable `empty(...)` over one already materialized value.
pub(in crate::interpreter) fn eval_empty_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_empty_result(evaluated_args, values)
}

/// Evaluates PHP's `empty(...)` language construct over eval-visible values.
pub(in crate::interpreter) fn eval_builtin_empty(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [arg] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let empty = eval_empty_arg(arg, context, scope, values)?;
    values.bool_value(empty)
}

/// Evaluates callable `empty(...)` over one already materialized value.
pub(in crate::interpreter) fn eval_empty_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [value] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let empty = !values.truthy(*value)?;
    values.bool_value(empty)
}

/// Evaluates one `empty` operand in PHP's QUIET fetch mode.
///
/// The `isset` twin, and quiet for the same reason: `empty($this->checkedLazyNodes[$id])` in
/// Symfony's `CheckCircularReferencesPass` is exactly this shape over a typed property the
/// class never assigns, and it raised where php answers `true`. See `eval_isset_arg` for why
/// the mode wraps the whole operand and where it stops.
pub(in crate::interpreter) fn eval_empty_arg(
    arg: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    context.push_quiet_property_fetch();
    let result = eval_empty_arg_quiet(arg, context, scope, values);
    context.pop_quiet_property_fetch();
    result
}

/// Evaluates one `empty` operand without warning or failing on missing variables.
fn eval_empty_arg_quiet(
    arg: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if let EvalExpr::ArrayGet { array, index } = arg {
        if is_globals_array(array) {
            let name = eval_global_name(index, context, scope, values)?;
            let value = read_global_value(&name, true, context, scope, values)?;
            let result = values.truthy(value);
            let released = eval_release_value(context, values, value);
            return result.and_then(|truthy| { released?; Ok(!truthy) });
        }
    }
    if let Some(empty) = nullsafe::evaluate(arg, context, scope, values)? {
        return Ok(empty);
    }
    if let EvalExpr::LoadVar(name) = arg {
        let Some(value) = visible_scope_cell(context, scope, name) else {
            eval_throw_if_unrepresentable(name, context, scope, values)?;
            return Ok(true);
        };
        return Ok(!values.truthy(value)?);
    }
    if let EvalExpr::PropertyGet { object, property } = arg {
        return with_eval_probe_operand(object, context, scope, values, |object, context, _, values| {
            property_empty(object, property, context, values)
        });
    }
    if let EvalExpr::DynamicPropertyGet { object, property } = arg {
        let early_name = if matches!(object.as_ref(), EvalExpr::LoadVar(_)) {
            Some(eval_dynamic_member_name(property, context, scope, values)?)
        } else { None };
        return with_eval_probe_operand(object, context, scope, values, |object, context, scope, values| {
            let property = match early_name {
                Some(name) => name,
                None => eval_dynamic_member_name(property, context, scope, values)?,
            };
            property_empty(object, &property, context, values)
        });
    }
    if let EvalExpr::NullsafePropertyGet { object, property } = arg {
        let object = eval_expr(object, context, scope, values)?;
        if values.is_null(object)? {
            return Ok(true);
        }
        if let Some(empty) = runtime_ops::simplexml_properties::empty(values, object, Some(property), None)? {
            return Ok(empty);
        }
        if !eval_property_isset_result(object, property, context, values)? {
            return Ok(true);
        }
        let value = eval_property_get_result(object, property, context, values)?;
        return empty_value(value, context, values);
    }
    if let EvalExpr::NullsafeDynamicPropertyGet { object, property } = arg {
        let object = eval_expr(object, context, scope, values)?;
        if values.is_null(object)? {
            return Ok(true);
        }
        let property = eval_dynamic_member_name(property, context, scope, values)?;
        if let Some(empty) = runtime_ops::simplexml_properties::empty(values, object, Some(&property), None)? {
            return Ok(empty);
        }
        if !eval_property_isset_result(object, &property, context, values)? {
            return Ok(true);
        }
        let value = eval_property_get_result(object, &property, context, values)?;
        return empty_value(value, context, values);
    }
    if let EvalExpr::StaticPropertyGet {
        class_name,
        property,
    } = arg
    {
        if !eval_static_property_isset_result(class_name, property, context, values)? {
            return Ok(true);
        }
        let value = eval_static_property_get_result(class_name, property, context, values)?;
        return empty_value(value, context, values);
    }
    if let EvalExpr::DynamicStaticPropertyGet {
        class_name,
        property,
    } = arg
    {
        let class_name = eval_expr(class_name, context, scope, values)?;
        let class_name = eval_dynamic_class_name(class_name, context, values)?;
        if !eval_static_property_isset_result(&class_name, property, context, values)? {
            return Ok(true);
        }
        let value = eval_static_property_get_result(&class_name, property, context, values)?;
        return empty_value(value, context, values);
    }
    if let EvalExpr::DynamicStaticPropertyNameGet {
        class_name,
        property,
    } = arg
    {
        let class_name = eval_expr(class_name, context, scope, values)?;
        let class_name = eval_dynamic_class_name(class_name, context, values)?;
        let property = eval_dynamic_member_name(property, context, scope, values)?;
        if !eval_static_property_isset_result(&class_name, &property, context, values)? {
            return Ok(true);
        }
        let value = eval_static_property_get_result(&class_name, &property, context, values)?;
        return empty_value(value, context, values);
    }
    if let EvalExpr::ArrayGet { array, index } = arg {
        let mut empty = false;
        with_eval_void_operands(&[array.as_ref(), index.as_ref()], context, scope, values,
            |args, context, _, values| {
                let array = args[0].borrowed();
                let index = args[1].borrowed();
                if values.type_tag(array)? == EVAL_TAG_OBJECT {
                    empty = eval_array_access_empty_result(array, index, context, values)?;
                } else {
                    let value = values.array_get(array, index)?;
                    let answer = values.truthy(value).map(|truthy| !truthy);
                    let released = eval_release_value(context, values, value);
                    empty = answer?;
                    released?;
                }
                Ok(())
            })?;
        return Ok(empty);
    }
    eval_condition(arg, context, scope, values).map(|truthy| !truthy)
}

/// Applies native XML content checks before ordinary magic-property probing.
fn property_empty(
    object: RuntimeCellHandle, property: &str, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if let Some(empty) = runtime_ops::simplexml_properties::empty(values, object, Some(property), None)? {
        return Ok(empty);
    }
    if !eval_property_isset_result(object, property, context, values)? { return Ok(true); }
    let value = eval_property_get_result(object, property, context, values)?;
    empty_value(value, context, values)
}

/// Reads a probe's truthiness and releases only an owned returned cell.
fn empty_value(
    value: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let truthy = values.truthy(value);
    let cleanup = release_expr_result(value, context, values);
    truthy.and_then(|truthy| cleanup.map(|()| !truthy))
}

/// Evaluates `empty($object[$key])` through `ArrayAccess::offsetExists()` and `offsetGet()`.
///
/// The `offsetGet()` result is an owned method return, released once its truthiness is read,
/// as `isset()` releases the `offsetExists()` answer (#1450); a destructor it triggers runs
/// through the eval release path.
fn eval_array_access_empty_result(
    object: RuntimeCellHandle,
    index: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if let Some(empty) = runtime_ops::simplexml_properties::empty(values, object, None, Some(index))? {
        return Ok(empty);
    }
    if !super::isset::eval_array_access_isset_result(object, index, context, values)? {
        return Ok(true);
    }
    let value = eval_array_get_result(object, index, context, values)?;
    let truthy = values.truthy(value);
    let released = eval_release_value(context, values, value);
    let truthy = truthy?;
    released?;
    Ok(!truthy)
}
