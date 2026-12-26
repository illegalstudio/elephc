//! Purpose:
//! Eval registry entry and implementation for `isset`.
//!
//! Called from:
//! - `crate::interpreter::builtins::symbols`.
//!
//! Key details:
//! - Direct calls stay source-sensitive so missing variables, object properties,
//!   array offsets, and ArrayAccess values keep PHP `isset()` semantics.

eval_builtin! {
    contract: "isset",
    area: Symbols,
    direct: Symbols,
    values: Symbols,
}

use super::super::super::*;

/// Evaluates PHP's `isset(...)` language construct over eval-visible values.
pub(in crate::interpreter) fn eval_isset_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_isset(args, context, scope, values)
}

/// Evaluates callable `isset(...)` over already materialized values.
pub(in crate::interpreter) fn eval_isset_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_isset_result(evaluated_args, values)
}

/// Evaluates PHP's `isset(...)` language construct over eval-visible values.
pub(in crate::interpreter) fn eval_builtin_isset(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    for arg in args {
        if !eval_isset_arg(arg, context, scope, values)? {
            return values.bool_value(false);
        }
    }
    values.bool_value(true)
}

/// Evaluates callable `isset(...)` over already materialized values.
pub(in crate::interpreter) fn eval_isset_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if evaluated_args.is_empty() {
        return Err(EvalStatus::RuntimeFatal);
    }
    for value in evaluated_args {
        if values.is_null(*value)? {
            return values.bool_value(false);
        }
    }
    values.bool_value(true)
}

/// Evaluates one `isset` operand without allocating a null cell for missing variables.
pub(in crate::interpreter) fn eval_isset_arg(
    arg: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if let EvalExpr::LoadVar(name) = arg {
        let Some(value) = visible_scope_cell(context, scope, name) else {
            return Ok(false);
        };
        return Ok(!values.is_null(value)?);
    }
    if let EvalExpr::PropertyGet { object, property } = arg {
        return with_eval_probe_operand(object, context, scope, values, |object, context, _, values| {
            eval_property_isset_result(object, property, context, values)
        });
    }
    if let EvalExpr::DynamicPropertyGet { object, property } = arg {
        let receiver = object;
        return with_eval_probe_operand(object, context, scope, values, |object, context, scope, values| {
            // A short-circuited chain never computes the property name.
            if chain_stopped(receiver, context) { return Ok(false); }
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            eval_property_isset_result(object, &property, context, values)
        });
    }
    if let EvalExpr::NullsafePropertyGet { object, property } = arg {
        return with_eval_probe_operand(object, context, scope, values, |object, context, _, values| {
            if values.is_null(object)? { return Ok(false); }
            eval_property_isset_result(object, property, context, values)
        });
    }
    if let EvalExpr::NullsafeDynamicPropertyGet { object, property } = arg {
        return with_eval_probe_operand(object, context, scope, values, |object, context, scope, values| {
            if values.is_null(object)? { return Ok(false); }
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            eval_property_isset_result(object, &property, context, values)
        });
    }
    if let EvalExpr::StaticPropertyGet {
        class_name,
        property,
    } = arg
    {
        return eval_static_property_isset_result(class_name, property, context, values);
    }
    if let EvalExpr::DynamicStaticPropertyGet {
        class_name,
        property,
    } = arg
    {
        let class_name = eval_expr(class_name, context, scope, values)?;
        let class_name = eval_dynamic_class_name(class_name, context, values)?;
        return eval_static_property_isset_result(&class_name, property, context, values);
    }
    if let EvalExpr::DynamicStaticPropertyNameGet {
        class_name,
        property,
    } = arg
    {
        let class_name = eval_expr(class_name, context, scope, values)?;
        let class_name = eval_dynamic_class_name(class_name, context, values)?;
        let property = eval_dynamic_member_name(property, context, scope, values)?;
        return eval_static_property_isset_result(&class_name, &property, context, values);
    }
    if let EvalExpr::ArrayGet { array, index } = arg {
        let mut exists = false;
        context.request_quiet_read();
        with_eval_void_operands(&[array.as_ref()], context, scope, values,
            |receivers, context, scope, values| {
                // A short-circuited chain never computes the offset.
                if chain_stopped(array, context) { return Ok(()); }
                let receiver = receivers[0].borrowed();
                with_eval_void_operands(&[index.as_ref()], context, scope, values,
                    |args, context, _, values| {
                        let index = args[0].borrowed();
                        if values.type_tag(receiver)? == EVAL_TAG_OBJECT {
                            exists = eval_array_access_isset_result(receiver, index, context, values)?;
                        } else {
                            eval_report_float_key(index, values)?;
                            let value = values.array_get(receiver, index)?;
                            let answer = values.is_null(value).map(|null| !null);
                            let released = eval_release_value(context, values, value);
                            exists = answer?;
                            released?;
                        }
                        Ok(())
                    })
            })?;
        return Ok(exists);
    }
    if matches!(arg, EvalExpr::Global(_)) { context.request_quiet_read(); }
    let value = eval_expr(arg, context, scope, values)?;
    Ok(!values.is_null(value)?)
}

/// Evaluates `isset($object[$key])` while borrowing its caller-owned receiver and key.
/// The enclosing probe owns cleanup; ordinary empty reuses the same key for offsetGet.
pub(in crate::interpreter) fn eval_array_access_isset_result(
    object: RuntimeCellHandle,
    index: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let result = match super::super::super::runtime_ops::simplexml_properties::dimension(
        values, object, elephc_builtin_contract::ObjectDimension::Isset, vec![index.borrowed()],
    )? {
        Some(value) => value,
        None => {
            if !eval_array_access_object_matches(object, context, values)? {
                return Err(EvalStatus::RuntimeFatal);
            }
            eval_method_call_result(object.borrowed(), "offsetExists", vec![index.borrowed()], context, values)?
        }
    };
    let exists = values.truthy(result);
    let released = eval_release_value(context, values, result);
    exists.and_then(|exists| released.map(|()| exists))
}

/// Returns whether an object operand implements the eval-visible `ArrayAccess` contract.
fn eval_array_access_object_matches(
    object: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let target_class = "ArrayAccess";
    super::is_a::dynamic_object_is_a(object, target_class, false, context, values)?
        .map_or_else(|| values.object_is_a(object, target_class, false), Ok)
}
