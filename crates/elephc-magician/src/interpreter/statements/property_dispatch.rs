//! Purpose:
//! Executes EvalIR instance, static, and dynamic property mutation statements.
//!
//! Called from:
//! - `crate::interpreter::statements::dispatch::execute_stmt()`.
//!
//! Key details:
//! - Object/class/member expressions retain their original source evaluation order.

use super::*;

/// Executes one property-oriented statement selected by the exhaustive statement dispatcher.
pub(super) fn execute_property_stmt(
    stmt: &EvalStmt,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalControl, EvalStatus> {
    match stmt {
        EvalStmt::PropertyReferenceBind {
            object,
            property,
            source,
        } => {
            let object = eval_expr(object, context, scope, values)?;
            eval_property_reference_bind_result(object, property, source, context, scope, values)?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicPropertyReferenceBind {
            object,
            property,
            source,
        } => {
            with_dynamic_property_receiver(object, property, context, scope, values, |object, property, context, scope, values| {
                eval_property_reference_bind_result(object, property, source, context, scope, values)
            })?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicPropertySet {
            object,
            property,
            value,
        } => {
            with_eval_named_property_write_operands(object, DimensionProperty::Dynamic(property), &[value],
                context, scope, values, |args, property, context, _, values| {
                validate_reflection_public_mirror_direct_write(args[0], property, context, values)?;
                eval_property_set_result(args[0], property, args[1], context, values)
            })?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicPropertyArrayAppend {
            object,
            property,
            value,
        } => {
            eval_property_dimension_write(object, DimensionProperty::Dynamic(property), None, None, value, context, scope, values)?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicPropertyArraySet {
            object,
            property,
            index,
            op,
            value,
        } => {
            eval_property_dimension_write(object, DimensionProperty::Dynamic(property), Some(index), *op, value, context, scope, values)?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicPropertyCompoundAssign {
            object,
            property,
            op,
            value,
        } => {
            with_eval_named_property_write_operands(object, DimensionProperty::Dynamic(property), &[value],
                context, scope, values, |args, property, context, _, values| {
                eval_property_compound_assign_result(args[0], property, *op, args[1], context, values)
            })?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicPropertyIncDec {
            object,
            property,
            increment,
        } => {
            with_eval_named_property_write_operands(object, DimensionProperty::Dynamic(property), &[],
                context, scope, values, |args, property, context, _, values| {
                eval_property_inc_dec_result(args[0], property, *increment, context, values)
            })?;
            Ok(EvalControl::None)
        }
        EvalStmt::PropertySet {
            object,
            property,
            value,
        } => {
            with_eval_property_write_operands(&[object, value], context, scope, values, |args, context, _, values| {
                validate_reflection_public_mirror_direct_write(args[0], property, context, values)?;
                eval_property_set_result(args[0], property, args[1], context, values)
            })?;
            Ok(EvalControl::None)
        }
        EvalStmt::PropertyArrayAppend {
            object,
            property,
            value,
        } => {
            eval_property_dimension_write(object, DimensionProperty::Literal(property), None, None, value, context, scope, values)?;
            Ok(EvalControl::None)
        }
        EvalStmt::PropertyArraySet {
            object,
            property,
            index,
            op,
            value,
        } => {
            eval_property_dimension_write(object, DimensionProperty::Literal(property), Some(index), *op, value, context, scope, values)?;
            Ok(EvalControl::None)
        }
        EvalStmt::PropertyCompoundAssign {
            object,
            property,
            op,
            value,
        } => {
            with_eval_property_write_operands(&[object, value], context, scope, values, |args, context, _, values| {
                eval_property_compound_assign_result(args[0], property, *op, args[1], context, values)
            })?;
            Ok(EvalControl::None)
        }
        EvalStmt::PropertyIncDec {
            object,
            property,
            increment,
        } => {
            with_eval_property_write_operands(&[object], context, scope, values, |args, context, _, values| {
                eval_property_inc_dec_result(args[0], property, *increment, context, values)
            })?;
            Ok(EvalControl::None)
        }
        EvalStmt::StaticPropertySet {
            class_name,
            property,
            value,
        } => {
            let value = eval_owned_expr(value, context, scope, values)?;
            let result = eval_static_property_set_result(class_name, property, value, context, values);
            eval_release_value(context, values, value)?;
            result?;
            Ok(EvalControl::None)
        }
        EvalStmt::StaticPropertyReferenceBind {
            class_name,
            property,
            source,
        } => {
            eval_static_property_reference_bind_result(
                class_name, property, source, context, scope, values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::StaticPropertyArrayAppend {
            class_name,
            property,
            value,
        } => {
            eval_static_property_array_append_result(
                class_name, property, value, context, scope, values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::StaticPropertyArraySet {
            class_name,
            property,
            index,
            op,
            value,
        } => {
            eval_static_property_array_set_result(
                class_name, property, index, *op, value, context, scope, values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::StaticPropertyIncDec {
            class_name,
            property,
            increment,
        } => {
            eval_static_property_inc_dec_result(
                class_name, property, *increment, context, values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertySet {
            class_name,
            property,
            value,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            let value = eval_owned_expr(value, context, scope, values)?;
            let result = eval_static_property_set_result(&class_name, property, value, context, values);
            eval_release_value(context, values, value)?;
            result?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertyReferenceBind {
            class_name,
            property,
            source,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            eval_static_property_reference_bind_result(
                &class_name,
                property,
                source,
                context,
                scope,
                values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertyArrayAppend {
            class_name,
            property,
            value,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            eval_static_property_array_append_result(
                &class_name,
                property,
                value,
                context,
                scope,
                values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertyArraySet {
            class_name,
            property,
            index,
            op,
            value,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            eval_static_property_array_set_result(
                &class_name,
                property,
                index,
                *op,
                value,
                context,
                scope,
                values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertyIncDec {
            class_name,
            property,
            increment,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            eval_static_property_inc_dec_result(
                &class_name,
                property,
                *increment,
                context,
                values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertyNameSet {
            class_name,
            property,
            value,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            let value = eval_owned_expr(value, context, scope, values)?;
            let result = eval_static_property_set_result(&class_name, &property, value, context, values);
            eval_release_value(context, values, value)?;
            result?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertyNameReferenceBind {
            class_name,
            property,
            source,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            eval_static_property_reference_bind_result(
                &class_name,
                &property,
                source,
                context,
                scope,
                values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertyNameArrayAppend {
            class_name,
            property,
            value,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            eval_static_property_array_append_result(
                &class_name,
                &property,
                value,
                context,
                scope,
                values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertyNameArraySet {
            class_name,
            property,
            index,
            op,
            value,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            eval_static_property_array_set_result(
                &class_name,
                &property,
                index,
                *op,
                value,
                context,
                scope,
                values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::DynamicStaticPropertyNameIncDec {
            class_name,
            property,
            increment,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            eval_static_property_inc_dec_result(
                &class_name,
                &property,
                *increment,
                context,
                values,
            )?;
            Ok(EvalControl::None)
        }
        EvalStmt::UnsetProperty { object, property } => {
            with_eval_void_operands(&[object], context, scope, values, |args, context, _, values| {
                eval_property_unset_result(args[0], property, context, values)
            })?;
            Ok(EvalControl::None)
        }
        EvalStmt::UnsetDynamicProperty { object, property } => {
            with_dynamic_property_receiver(object, property, context, scope, values, |object, property, context, _, values| {
                eval_property_unset_result(object, property, context, values)
            })?;
            Ok(EvalControl::None)
        }
        EvalStmt::UnsetStaticProperty {
            class_name,
            property,
        } => {
            eval_static_property_unset_result(class_name, property, context, values)?;
            Ok(EvalControl::None)
        }
        EvalStmt::UnsetDynamicStaticProperty {
            class_name,
            property,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            eval_static_property_unset_result(&class_name, property, context, values)?;
            Ok(EvalControl::None)
        }
        EvalStmt::UnsetDynamicStaticPropertyName {
            class_name,
            property,
        } => {
            let class_name = eval_expr(class_name, context, scope, values)?;
            let class_name = eval_dynamic_class_name(class_name, context, values)?;
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            eval_static_property_unset_result(&class_name, &property, context, values)?;
            Ok(EvalControl::None)
        }
        _ => unreachable!("property dispatcher received a non-property statement"),
    }
}

/// Owns a receiver and resolves its runtime property name in PHP's order: a plain variable is
/// fetched after the name, so it is the value left by any code the name expression ran.
fn with_dynamic_property_receiver<V: RuntimeValueOps>(
    object: &EvalExpr,
    property: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    consume: impl FnOnce(RuntimeCellHandle, &str, &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V)
        -> Result<(), EvalStatus>,
) -> Result<(), EvalStatus> {
    let early = if matches!(object, EvalExpr::LoadVar(_)) {
        Some(eval_dynamic_member_name(property, context, scope, values)?)
    } else { None };
    with_eval_void_operands(&[object], context, scope, values, |args, context, scope, values| {
        let property = match early {
            Some(name) => name,
            None => eval_dynamic_member_name(property, context, scope, values)?,
        };
        consume(args[0], &property, context, scope, values)
    })
}
