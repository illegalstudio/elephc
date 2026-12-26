//! Purpose:
//! Evaluates EvalIR expressions, match expressions, and function-like calls.
//!
//! Called from:
//! - `crate::interpreter::statements` for expression statements and expression-bearing statements.
//! - Eval builtin modules when they need to evaluate unevaluated argument expressions.
//!
//! Key details:
//! - PHP call argument evaluation order is preserved before binding or ABI-like materialization.
//! - Language constructs such as `eval`, `isset`, `empty`, and `unset` receive unevaluated expressions.

use super::*;

mod calls;
mod closures;
mod control_operators;

use closures::eval_closure_expr;
use control_operators::{eval_constant_property_receiver, eval_error_suppressed_expr, eval_throw_expr};
pub(in crate::interpreter) use control_operators::eval_throwable_operand;
pub(in crate::interpreter) use closures::eval_closure_object_expr;

pub(in crate::interpreter) use calls::*;
mod array_operators;
mod evaluation;
mod ordinary_reads;
mod nullsafe_chain;
mod global_variables;
mod sequences;
pub(in crate::interpreter) use sequences::eval_overloaded_container;
mod owned;

pub(in crate::interpreter) use nullsafe_chain::chain_stopped;
use nullsafe_chain::{ran_link, skip_link};
use owned::*;
pub(in crate::interpreter) use owned::{copy_scope_value, eval_output_expr, eval_output_value};

pub(in crate::interpreter) use evaluation::{
    eval_array_access_object_matches, eval_array_get_result, eval_binary_result, eval_cast_value,
    eval_dynamic_class_name, eval_dynamic_member_name, eval_match_expr, eval_refuse_directory_new,
    eval_refuse_directory_reflection_new,
};
pub(in crate::interpreter) use ordinary_reads::{eval_array_read_result, eval_warn_missing_property};
use evaluation::*;

/// Evaluates one expression to an opaque runtime-cell handle.
pub(in crate::interpreter) fn eval_expr(
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_expr_with_result_ownership(expr, context, scope, values, false)
}

/// Evaluates a value that can be stored or returned independently of the current scope.
pub(in crate::interpreter) fn eval_owned_expr(
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let value = eval_expr_with_result_ownership(expr, context, scope, values, true)?;
    if value.is_borrowed() {
        copy_scope_value(value, context, values)
    } else {
        Ok(value)
    }
}

/// Evaluates the operand of `isset`, `empty` or `??`, whose missing variables, keys and
/// properties answer `null` without a warning.
pub(in crate::interpreter) fn eval_quiet_owned_expr(
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    context.request_quiet_read();
    eval_owned_expr(expr, context, scope, values)
}

/// Reads a property inside a probe: an unset one answers `null` as PHP's `BP_VAR_IS` fetch does.
fn eval_quiet_property_expr(
    object: &EvalExpr,
    property: QuietProperty<'_>,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    context.request_quiet_read();
    let receiver = object;
    with_owned_receiver(object, context, scope, values, |object, context, scope, values| {
        // A short-circuited chain skips the rest of it, a dynamic property name included.
        if chain_stopped(receiver, context) { return skip_link(context, values); }
        let property = match property {
            QuietProperty::Named(property) => property.to_string(),
            QuietProperty::Dynamic(property) => eval_dynamic_member_name(property, context, scope, values)?,
        };
        let result = eval_property_quiet_fetch_reads(object, &property, context, values).and_then(|reads| {
            if !reads { return values.null(); }
            eval_property_get_with_result_ownership(object, &property, context, values, true)
        });
        ran_link(result, context)
    })
}

/// Property operand of a quiet read.
enum QuietProperty<'a> {
    /// `$object->name`.
    Named(&'a str),
    /// `$object->{$name}`.
    Dynamic(&'a EvalExpr),
}

/// Reports whether evaluating the expression itself, not its operands, can run PHP code: a
/// call, an autoload, a magic method, a property hook or a `__toString()`.
fn enters_php_code(expr: &EvalExpr) -> bool {
    !matches!(
        expr,
        EvalExpr::AtLine { .. } | EvalExpr::Const(_) | EvalExpr::LoadVar(_) | EvalExpr::Magic(_)
            | EvalExpr::Assign { .. } | EvalExpr::Closure { .. } | EvalExpr::Array(_)
            | EvalExpr::NullCoalesce { .. } | EvalExpr::Ternary { .. } | EvalExpr::Unary { .. }
            | EvalExpr::Match { .. } | EvalExpr::DeferredDefaultError(_)
    ) && !matches!(expr, EvalExpr::Binary { op, .. } if *op != EvalBinOp::Concat)
}

/// Evaluates an expression and hands its value to PHP: only a hidden slot keeps the mark that
/// makes a collected argument name such as `"0"` stay a string key.
fn eval_expr_with_result_ownership(
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
    own_result: bool,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let value = eval_marked_expr(expr, context, scope, values, own_result)?;
    Ok(match expr {
        EvalExpr::LoadVar(name) if name.starts_with('\0') => value,
        // The located expression inside already decided.
        EvalExpr::AtLine { .. } => value,
        _ => value.unnamed(),
    })
}

/// Preserves expression evaluation order while optionally owning the selected result.
fn eval_marked_expr(
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
    own_result: bool,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // A probe asks for one quiet read; only the postfix chain below hands the request on.
    let quiet = context.take_quiet_read();
    // Compiled code publishes its own position, so take ours back once it returns.
    let _site = enters_php_code(expr).then(SiteGuard::new);
    match expr {
        EvalExpr::AtLine { line, keep, value } => {
            let previous = diagnostic_site::set_line(*line);
            if quiet { context.request_quiet_read(); }
            let result = eval_expr_with_result_ownership(value, context, scope, values, own_result);
            if !keep { diagnostic_site::set_line(previous); }
            result
        }
        EvalExpr::DeferredDefaultError(message) => throwables::eval_throw_error(message, context, values),
        EvalExpr::Yield { key, value } => {
            eval_yield(key.as_deref(), value.as_deref(), context, scope, values)
        }
        EvalExpr::YieldFrom(source) => eval_yield_from(source, context, scope, values),
        EvalExpr::Array(elements) => {
            if elements
                .iter()
                .any(|element| {
                    array_spread(element).is_some() || native_default_array_spread(element).is_some() || matches!(
                        element,
                        EvalArrayElement::KeyValue { .. }
                            | EvalArrayElement::KeyReference { .. }
                    )
                })
            {
                eval_assoc_array(elements, context, scope, values)
            } else {
                eval_indexed_array(elements, context, scope, values)
            }
        }
        EvalExpr::PropertyGet { object, property } if quiet =>
            eval_quiet_property_expr(object, QuietProperty::Named(property), context, scope, values),
        EvalExpr::DynamicPropertyGet { object, property } if quiet =>
            eval_quiet_property_expr(object, QuietProperty::Dynamic(property), context, scope, values),
        EvalExpr::ArrayGet { array: receiver, index } => {
            if quiet { context.request_quiet_read(); }
            // Taken before the operands run, so it marks this read and no nested one.
            let update = context.element_update_read.take();
            with_eval_operands(&[receiver], context, scope, values, |array, context, scope, values| {
                // A short circuit skips the key too.
                if chain_stopped(receiver, context) { return skip_link(context, values); }
                let result = with_eval_operands(&[index], context, scope, values, |key, context, _, values| {
                    if let Some(increment) = update {
                        if values.type_tag(array[0])? == EVAL_TAG_STRING {
                            let message = if increment {
                                "Cannot increment/decrement string offsets"
                            } else {
                                "Cannot use assign-op operators with string offsets"
                            };
                            return eval_throw_error(message, context, values);
                        }
                    }
                    // A string offset has its own diagnostic, and an object receives the float.
                    if matches!(values.type_tag(array[0])?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
                        eval_report_float_key(key[0], values)?;
                    }
                    let result = if quiet {
                        eval_array_get_result(array[0], key[0], context, values)?
                    } else if update.is_some() && values.type_tag(array[0])? == EVAL_TAG_NULL {
                        // An update turns the missing container into an array first, so PHP
                        // names the key rather than the null it came from.
                        let empty = values.array_new(0)?;
                        let read = eval_array_read_result(empty, key[0], context, values);
                        let released = eval_release_value(context, values, empty);
                        let read = read?;
                        released?;
                        read
                    } else {
                        eval_array_read_result(array[0], key[0], context, values)?
                    };
                    if result.is_borrowed() { values.retain(result) } else { Ok(result) }
                });
                ran_link(result, context)
            })
        }
        EvalExpr::Call { name, args } => eval_call(name, args, context, scope, values),
        EvalExpr::Cast { target, expr } => eval_cast_expr(target, expr, context, scope, values),
        EvalExpr::Const(value) => eval_const(value, values),
        EvalExpr::ConstFetch(name) => eval_const_fetch(name, context, values),
        EvalExpr::Closure {
            function,
            captures,
            is_static,
        } => eval_closure_expr(function, captures, *is_static, context, scope, values),
        EvalExpr::FunctionCallable {
            name,
            fallback_name,
        } => eval_function_callable_expr(name, fallback_name.as_deref(), context, values),
        EvalExpr::InvokableCallable { object } => {
            eval_invokable_callable_expr(object, context, scope, values)
        }
        EvalExpr::MethodCallable { object, method } => {
            eval_method_callable_expr(object, method, context, scope, values)
        }
        EvalExpr::StaticMethodCallable { class_name, method } => {
            eval_static_method_callable_expr(class_name, method, context, scope, values)
        }
        EvalExpr::DynamicStaticMethodCallable { class_name, method } => {
            eval_dynamic_static_method_callable_expr(class_name, method, context, scope, values)
        }
        EvalExpr::DynamicCall { callee, args } => {
            eval_dynamic_call(callee, args, context, scope, values)
        }
        EvalExpr::DynamicMethodCall {
            object,
            method,
            args,
        } => {
            with_eval_operands(&[object], context, scope, values, |receiver, context, scope, values| {
                if chain_stopped(object, context) { return skip_link(context, values); }
                let method = eval_dynamic_member_name(method, context, scope, values)?;
                let result = with_eval_object_method_arguments(args, receiver[0], &method, context, scope, values, |arguments, context, _, values| {
                    eval_method_call_result_with_evaluated_args(receiver[0], &method, arguments, context, values)
                });
                ran_link(result, context)
            })
        }
        EvalExpr::DynamicNewObject { class_name, args } => {
            with_eval_operands(&[class_name], context, scope, values, |receiver, context, scope, values| {
                let class_name = eval_dynamic_class_name(receiver[0], context, values)?;
                eval_refuse_directory_new(&class_name, context, values)?;
                let modes = CallArgumentModes::for_constructor(&class_name, context);
                with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |arguments, context, scope, values| {
                    eval_new_object_result(&class_name, arguments, context, scope, values)
                })
            })
        }
        EvalExpr::DynamicPropertyGet { object: receiver, property } => {
            with_owned_receiver(receiver, context, scope, values, |object, context, scope, values| {
                if chain_stopped(receiver, context) { return skip_link(context, values); }
                let property = eval_dynamic_member_name(property, context, scope, values)?;
                let result = eval_property_get_with_result_ownership(object, &property, context, values, true)
                    .and_then(|result| eval_warn_missing_property(object, &property, result, context, values));
                ran_link(result, context)
            })
        }
        EvalExpr::DynamicStaticMethodCall {
            class_name,
            method,
            args,
        } => {
            with_eval_operands(&[class_name], context, scope, values, |receiver, context, scope, values| {
                let class_name = eval_dynamic_class_name(receiver[0], context, values)?;
                let method = eval_dynamic_member_name(method, context, scope, values)?;
                let modes = CallArgumentModes::for_class_method(&class_name, &method, true, context);
                with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |arguments, context, scope, values| {
                    eval_static_method_call_result_from_scope(&class_name, &method, arguments, scope, context, values)
                })
            })
        }
        EvalExpr::DynamicStaticPropertyGet {
            class_name,
            property,
        } => with_eval_operands(&[class_name], context, scope, values, |classes, context, _, values| {
            let class_name = eval_dynamic_class_name(classes[0], context, values)?;
            eval_static_property_get_with_result_ownership(&class_name, property, context, values, own_result)
        }),
        EvalExpr::DynamicStaticPropertyNameGet {
            class_name,
            property,
        } => with_eval_operands(&[class_name], context, scope, values, |classes, context, scope, values| {
            let class_name = eval_dynamic_class_name(classes[0], context, values)?;
            let property = eval_dynamic_member_name(property, context, scope, values)?;
            eval_static_property_get_with_result_ownership(&class_name, &property, context, values, own_result)
        }),
        EvalExpr::DynamicClassConstantFetch {
            class_name,
            constant,
        } => with_eval_operands(&[class_name], context, scope, values, |classes, context, _, values| {
            let class_name = eval_dynamic_class_name(classes[0], context, values)?;
            eval_class_constant_fetch_result(&class_name, constant, context, values)
        }),
        EvalExpr::DynamicClassConstantNameFetch {
            class_name,
            constant,
        } => with_eval_operands(&[class_name], context, scope, values, |classes, context, scope, values| {
            let class_name = eval_dynamic_class_name(classes[0], context, values)?;
            let constant = eval_dynamic_member_name(constant, context, scope, values)?;
            eval_class_constant_fetch_result(&class_name, &constant, context, values)
        }),
        EvalExpr::DynamicClassNameFetch { class_name } => with_eval_operands(
            &[class_name],
            context,
            scope,
            values,
            |classes, context, _, values| {
                eval_dynamic_class_name_fetch_result(classes[0], context, values)
            },
        ),
        EvalExpr::Include {
            path,
            required,
            once,
        } => eval_include_expr(path, *required, *once, context, scope, values),
        EvalExpr::InstanceOf { value, target } => {
            eval_instanceof_expr(value, target, context, scope, values)
        }
        EvalExpr::LoadVar(name) => {
            if let Some(value) = visible_scope_cell(context, scope, name) {
                if own_result { copy_scope_value(value, context, values) } else { Ok(value) }
            } else {
                if !quiet { values.warning(&format!("Warning: Undefined variable ${name}\n"))?; }
                values.null()
            }
        }
        EvalExpr::Assign { name, value } => {
            let value = eval_owned_expr(value, context, scope, values)?;
            for replaced in assign_owned_scope_cell(
                context,
                scope,
                name.clone(),
                value,
                values,
            )? {
                eval_release_value(context, values, replaced)?;
            }
            // The scope owns the stored cell; the expression result borrows that owner so
            // `eval_owned_expr` retains once when the surrounding call needs its own lease.
            Ok(value.borrowed())
        }
        EvalExpr::Global(name) => global_variables::eval_global_read(name, quiet, context, scope, values),
        EvalExpr::GlobalsArray => global_variables::eval_globals_array(context, scope, values),
        EvalExpr::ReferenceOf(place) => eval_reference_of(place, context, scope, values),
        EvalExpr::ReferenceCell(name) => match visible_scope_cell(context, scope, name) {
            Some(cell) => values.retain(cell),
            None => Err(EvalStatus::RuntimeFatal),
        },
        EvalExpr::Sequence { body, result, temps } =>
            sequences::eval_sequence(body, result, temps, context, scope, values),
        EvalExpr::AssignedValue { target, value } =>
            sequences::eval_assigned_value(target, value, context, scope, values),
        EvalExpr::OverloadedContainer { object, property, local } =>
            sequences::eval_overloaded_container(object, property, local, context, scope, values),
        EvalExpr::ListElement { source, key } =>
            sequences::eval_list_element(source, key, context, scope, values),
        EvalExpr::PropertyCompoundAssign { object, property, dynamic, op, value } =>
            eval_property_compound_expression(object, property, *dynamic, *op, value, context, scope, values),
        EvalExpr::PropertyIncDec { object, property, dynamic, increment, prefix } =>
            eval_property_inc_dec_expression(object, property, *dynamic, *increment, *prefix, context, scope, values),
        EvalExpr::Magic(magic) => eval_magic_const(magic, context, values),
        EvalExpr::Match {
            subject,
            arms,
            default,
        } => eval_match_expr(subject, arms, default.as_deref(), context, scope, values, own_result),
        EvalExpr::Clone(object) => with_eval_operands(
            &[object.as_ref()],
            context,
            scope,
            values,
            |args, context, _, values| eval_object_clone_result(args[0], context, values),
        ),
        EvalExpr::NamespacedCall {
            name,
            fallback_name,
            args,
        } => eval_namespaced_call(name, fallback_name, args, context, scope, values),
        EvalExpr::NamespacedConstFetch {
            name,
            fallback_name,
        } => eval_namespaced_const_fetch(name, fallback_name, context, values),
        EvalExpr::NewObject { class_name, args } => {
            let class = eval_new_object_class_name(class_name, context).unwrap_or_else(|_| class_name.clone());
            eval_refuse_directory_new(&class, context, values)?;
            let modes = CallArgumentModes::for_constructor(&class, context);
            with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |arguments, context, scope, values| {
                let class_name = eval_new_object_class_name(class_name, context)?;
                eval_new_object_result(&class_name, arguments, context, scope, values)
            })
        }
        EvalExpr::NewAnonymousClass { class, args } => {
            ensure_eval_anonymous_class_decl(class, context, scope, values)?;
            let modes = CallArgumentModes::for_constructor(class.name(), context);
            with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |arguments, context, scope, values| {
                let class = context.class(class.name()).cloned().ok_or(EvalStatus::RuntimeFatal)?;
                eval_dynamic_class_new_object(&class, arguments, context, scope, values)
            })
        }
        EvalExpr::StaticMethodCall {
            class_name,
            method,
            args,
        } => {
            let class = resolve_eval_static_method_receiver(class_name, context).map(|receiver| receiver.dispatch_class)
                .unwrap_or_else(|_| class_name.clone());
            let modes = CallArgumentModes::for_class_method(&class, method, true, context);
            with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |evaluated_args, context, scope, values| {
            let concrete = ensure_generic_class(class_name, Some(&evaluated_args), method, context, scope, values)?;
            eval_static_method_call_result_from_scope(
                &concrete,
                method,
                evaluated_args,
                scope,
                context,
                values,
            )
            })
        },
        EvalExpr::StaticPropertyGet {
            class_name,
            property,
        } => {
            let concrete = ensure_generic_class(class_name, None, "", context, scope, values)?;
            eval_static_property_get_with_result_ownership(&concrete, property, context, values, own_result)
        },
        EvalExpr::ClassConstantFetch {
            class_name,
            constant,
        } => {
            let concrete = ensure_generic_class(class_name, None, "", context, scope, values)?;
            eval_class_constant_fetch_result(&concrete, constant, context, values)
        },
        EvalExpr::ClassNameFetch { class_name } => {
            let concrete = ensure_generic_class(class_name, None, "", context, scope, values)?;
            eval_class_name_fetch_result(&concrete, context, values)
        }
        EvalExpr::MethodCall {
            object,
            method,
            args,
        } => with_eval_operands(&[object], context, scope, values, |receiver, context, scope, values| {
            if chain_stopped(object, context) { return skip_link(context, values); }
            let result = with_eval_object_method_arguments(args, receiver[0], method, context, scope, values, |arguments, context, _, values| {
                eval_method_call_result_with_evaluated_args(receiver[0], method, arguments, context, values)
            });
            ran_link(result, context)
        }),
        EvalExpr::NullsafeMethodCall {
            object,
            method,
            args,
        } => with_eval_operands(&[object], context, scope, values, |receiver, context, scope, values| {
            if values.is_null(receiver[0])? {
                return skip_link(context, values);
            }
            let result = with_eval_object_method_arguments(args, receiver[0], method, context, scope, values, |arguments, context, _, values| {
                eval_method_call_result_with_evaluated_args(receiver[0], method, arguments, context, values)
            });
            ran_link(result, context)
        }),
        EvalExpr::NullsafeDynamicMethodCall {
            object,
            method,
            args,
        } => with_eval_operands(&[object], context, scope, values, |receiver, context, scope, values| {
            if values.is_null(receiver[0])? {
                return skip_link(context, values);
            }
            let method = eval_dynamic_member_name(method, context, scope, values)?;
            let result = with_eval_object_method_arguments(args, receiver[0], &method, context, scope, values, |arguments, context, _, values| {
                eval_method_call_result_with_evaluated_args(receiver[0], &method, arguments, context, values)
            });
            ran_link(result, context)
        }),
        EvalExpr::NullCoalesce { value, default } => {
            let value = if let EvalExpr::LoadVar(name) = value.as_ref() {
                match visible_scope_cell(context, scope, name) {
                    Some(value) if own_result => copy_scope_value(value, context, values)?,
                    Some(value) => value,
                    None => values.null()?,
                }
            } else {
                context.request_quiet_read();
                eval_expr_with_result_ownership(value, context, scope, values, own_result)?
            };
            if values.is_null(value)? {
                release_expr_result(value, context, values)?;
                eval_expr(default, context, scope, values)
            } else {
                Ok(value)
            }
        }
        EvalExpr::NullsafePropertyGet { object, property } => {
            if quiet { context.request_quiet_read(); }
            with_owned_receiver(object, context, scope, values, |object, context, _scope, values| {
                if values.is_null(object)? { return skip_link(context, values); }
                let result = eval_property_get_with_result_ownership(object, property, context, values, true)
                    .and_then(|result| {
                        if quiet { Ok(result) } else { eval_warn_missing_property(object, property, result, context, values) }
                    });
                ran_link(result, context)
            })
        }
        EvalExpr::NullsafeDynamicPropertyGet { object, property } => {
            if quiet { context.request_quiet_read(); }
            with_owned_receiver(object, context, scope, values, |object, context, scope, values| {
                if values.is_null(object)? { return skip_link(context, values); }
                let property = eval_dynamic_member_name(property, context, scope, values)?;
                let result = eval_property_get_with_result_ownership(object, &property, context, values, true)
                    .and_then(|result| {
                        if quiet { Ok(result) } else { eval_warn_missing_property(object, &property, result, context, values) }
                    });
                ran_link(result, context)
            })
        }
        EvalExpr::PropertyGet { object: receiver, property } => {
            with_owned_receiver(receiver, context, scope, values, |object, context, _scope, values| {
                if chain_stopped(receiver, context) { return skip_link(context, values); }
                let result = eval_property_get_with_result_ownership(object, property, context, values, true)
                    .and_then(|result| eval_warn_missing_property(object, property, result, context, values));
                ran_link(result, context)
            })
        }
        EvalExpr::Print(inner) => {
            eval_output_expr(inner, context, scope, values)?;
            values.int(1)
        }
        EvalExpr::Ternary {
            condition,
            then_branch,
            else_branch,
        } => {
            if let Some(then_branch) = then_branch {
                let selected = if eval_condition(condition, context, scope, values)? {
                    then_branch
                } else {
                    else_branch
                };
                return eval_expr(selected, context, scope, values);
            }
            let condition = eval_owned_expr(condition, context, scope, values)?;
            let truthy = eval_truthy(condition, context, values);
            if matches!(truthy, Ok(true)) { return Ok(condition); }
            let released = eval_release_value(context, values, condition);
            truthy?;
            released?;
            eval_expr(else_branch, context, scope, values)
        }
        EvalExpr::Unary { op, expr } => eval_unary_expr(*op, expr, context, scope, values),
        EvalExpr::Binary { op, left, right } => eval_binary_expr(*op, left, right, context, scope, values),
        EvalExpr::ErrorSuppress(operand) => {
            eval_error_suppressed_expr(operand, own_result, context, scope, values)
        }
        EvalExpr::Throw(operand) => eval_throw_expr(operand, context, scope, values),
        EvalExpr::ConstantPropertyReceiver { object, nullsafe } => {
            eval_constant_property_receiver(object, *nullsafe, own_result, context, scope, values)
        }
    }
}

pub(in crate::interpreter) use global_variables::global_scope_of;
