//! Purpose:
//! Executes generated/AOT instance and static methods through native bridge scopes.
//!
//! Called from:
//! - Method, static-method, Reflection, and call_user_func dispatch.
//!
//! Key details:
//! - Checked and unchecked entry points share binding, bridge scope, and reference-mode handling.

use super::*;
use crate::runtime_hooks::owner_frames::with_runtime_owners;

/// Calls one generated/AOT method from positional values and a prevalidated bridge scope.
pub(in crate::interpreter) fn eval_native_method_with_positional_values_unchecked_bridge_scope(
    object: RuntimeCellHandle,
    class_name: &str,
    method_name: &str,
    values_args: Vec<RuntimeCellHandle>,
    bridge_scope: Option<&str>,
    called_class_scope: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_native_method_with_evaluated_args_unchecked_bridge_scope(
        object,
        class_name,
        method_name,
        positional_native_method_args(values_args),
        bridge_scope,
        called_class_scope,
        context,
        values,
    )
}

/// Wraps already evaluated positional values for native signature binding.
fn positional_native_method_args(values: Vec<RuntimeCellHandle>) -> Vec<EvaluatedCallArg> {
    values
        .into_iter()
        .map(|value| EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value,
            ref_target: None,
        })
        .collect()
}

/// Calls one generated/AOT instance method after native signature binding.
pub(in crate::interpreter) fn eval_native_method_with_evaluated_args(
    object: RuntimeCellHandle,
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_native_method_with_evaluated_args_bridge_scope(
        object,
        class_name,
        method_name,
        evaluated_args,
        None,
        None,
        context,
        values,
    )
}

/// Calls one generated/AOT instance method after validation with an optional bridge scope.
pub(super) fn eval_native_method_with_evaluated_args_bridge_scope(
    object: RuntimeCellHandle,
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    bridge_scope: Option<&str>,
    called_class_scope: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut resolved_bridge_scope = bridge_scope.map(str::to_string);
    if resolved_bridge_scope.is_none() {
        if let Some(shadow_scope) =
            eval_private_scope_shadow_bridge_scope(class_name, method_name, context, values)?
        {
            // The calling scope's own private method shadows any override on
            // the receiver's class; access is inherently allowed, so skip the
            // hierarchy resolution (it would find the override instead).
            return eval_native_method_with_evaluated_args_unchecked_bridge_scope(
                object,
                class_name,
                method_name,
                evaluated_args,
                Some(&shadow_scope),
                called_class_scope,
                context,
                values,
            );
        }
    }
    let metadata =
        eval_aot_method_dispatch_metadata_in_hierarchy(class_name, method_name, context, values)?;
    if let Some((declaring_class, visibility, _, is_abstract)) = metadata {
        if resolved_bridge_scope.is_none() {
            resolved_bridge_scope = Some(declaring_class.clone());
        }
        if !is_abstract
            && validate_eval_member_access(&declaring_class, visibility, context).is_err()
        {
            if eval_native_instance_magic_method_available(class_name, context, values)? {
                return eval_native_magic_instance_method_call(
                    object,
                    class_name,
                    method_name,
                    evaluated_args,
                    context,
                    values,
                );
            }
            return eval_throw_method_access_error(
                &declaring_class,
                method_name,
                visibility,
                context,
                values,
            );
        }
    } else if eval_native_instance_magic_method_available(class_name, context, values)? {
        return eval_native_magic_instance_method_call(
            object,
            class_name,
            method_name,
            evaluated_args,
            context,
            values,
        );
    }
    eval_native_method_with_evaluated_args_unchecked_bridge_scope(
        object,
        class_name,
        method_name,
        evaluated_args,
        resolved_bridge_scope.as_deref(),
        called_class_scope,
        context,
        values,
    )
}

/// Calls one generated/AOT instance method without enforcing member visibility.
pub(super) fn eval_native_method_with_evaluated_args_unchecked(
    object: RuntimeCellHandle,
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_native_method_with_evaluated_args_unchecked_bridge_scope(
        object,
        class_name,
        method_name,
        evaluated_args,
        None,
        None,
        context,
        values,
    )
}

/// Calls one generated/AOT instance method without visibility checks using an optional bridge scope.
pub(in crate::interpreter) fn eval_native_method_with_evaluated_args_unchecked_bridge_scope(
    object: RuntimeCellHandle,
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    bridge_scope: Option<&str>,
    called_class_scope: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_native_method_with_evaluated_args_unchecked_bridge_scope_with_ref_mode(
        object,
        class_name,
        method_name,
        evaluated_args,
        bridge_scope,
        called_class_scope,
        EvalByRefBindingMode::RequireTarget,
        context,
        values,
    )
}

/// Calls one generated/AOT instance method for `call_user_func()` by-value by-ref degradation.
pub(in crate::interpreter) fn eval_native_method_with_evaluated_args_for_call_user_func_unchecked_bridge_scope(
    object: RuntimeCellHandle,
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    bridge_scope: Option<&str>,
    called_class_scope: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let signature_owner = bridge_scope.unwrap_or(class_name);
    let callable_name = format!("{}::{}", signature_owner.trim_start_matches('\\'), method_name);
    eval_native_method_with_evaluated_args_unchecked_bridge_scope_with_ref_mode(
        object,
        class_name,
        method_name,
        evaluated_args,
        bridge_scope,
        called_class_scope,
        EvalByRefBindingMode::WarnByValue {
            callable_name: &callable_name,
        },
        context,
        values,
    )
}

/// Calls one generated/AOT instance method with a selected by-reference binding mode.
pub(super) fn eval_native_method_with_evaluated_args_unchecked_bridge_scope_with_ref_mode(
    object: RuntimeCellHandle,
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    bridge_scope: Option<&str>,
    called_class_scope: Option<&str>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let signature_owner = bridge_scope.unwrap_or(class_name);
    // PHP names the declaring class in a return-type diagnostic, not the called subclass.
    let callee = format!("{}::{}", signature_owner.trim_start_matches('\\'), method_name);
    let signature = number_scalar_binding_signature(signature_owner,
        native_dispatch_signature(signature_owner, class_name, method_name, context));
    let return_type = signature.as_ref().and_then(|signature| signature.return_type().cloned());
    let bound_args =
        bind_native_callable_bound_args_with_mode(signature, evaluated_args, Some(&callee), by_ref_mode, context, values)?;
    let result = with_runtime_owners(&bound_args, || {
        let result = if let Some(scope) = bridge_scope {
            eval_native_method_call_with_scope(
                scope,
                called_class_scope,
                object,
                method_name,
                native_bound_arg_values(&bound_args),
                context,
                values,
            )
        } else {
            // Like the scoped path, the method runs as a native frame of this eval context.
            let _native_context = push_native_frame_context(context);
            values.method_call(object, method_name, native_bound_arg_values(&bound_args))
        };
        let writeback = write_back_native_callable_ref_args(&bound_args, context, values);
        let result = match (result, writeback) {
            (Ok(result), Err(status)) => {
                let _ = release_expr_result(result, context, values);
                Err(status)
            }
            (Err(status), _) => Err(status),
            (Ok(result), Ok(())) => eval_declared_native_return_value(
                Some(&callee),
                return_type.as_ref(),
                Some(signature_owner),
                called_class_scope.or(Some(class_name)),
                result,
                context,
                values,
            ),
        };
        result
    });
    finish_native_bound_call(result, &bound_args, context, values)
}

/// Returns the signature of the body an instance call enters.
///
/// It is the declaring class's signature, except for `Exception::getCode()`: PHP reports
/// `Exception` as its declaring class for every receiver, yet the PDO prelude implements it again
/// in `PDOException`, with another return type. The receiver's own registration describes that body.
fn native_dispatch_signature(
    signature_owner: &str,
    class_name: &str,
    method_name: &str,
    context: &ElephcEvalContext,
) -> Option<NativeCallableSignature> {
    let retained_owner = signature_owner.trim_start_matches('\\').eq_ignore_ascii_case("Exception")
        && method_name.eq_ignore_ascii_case("getCode");
    retained_owner
        .then(|| context.native_method_signature(class_name, method_name))
        .flatten()
        .or_else(|| context.native_method_signature(signature_owner, method_name))
}

/// Calls one generated/AOT static method after native signature binding.
pub(in crate::interpreter) fn eval_native_static_method_with_evaluated_args(
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_native_static_method_with_evaluated_args_bridge_scope(
        class_name,
        method_name,
        evaluated_args,
        None,
        None,
        context,
        values,
    )
}

/// Calls one generated/AOT static method after validation with an optional bridge scope.
pub(super) fn eval_native_static_method_with_evaluated_args_bridge_scope(
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    bridge_scope: Option<&str>,
    called_class_scope: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut resolved_bridge_scope = bridge_scope.map(str::to_string);
    let metadata =
        eval_aot_method_dispatch_metadata_in_hierarchy(class_name, method_name, context, values)?;
    if let Some((declaring_class, visibility, is_static, is_abstract)) = metadata {
        if resolved_bridge_scope.is_none() {
            resolved_bridge_scope = Some(declaring_class.clone());
        }
        if is_static
            && !is_abstract
            && validate_eval_member_access(&declaring_class, visibility, context).is_err()
        {
            if eval_native_static_magic_method_available(class_name, context, values)? {
                return eval_native_magic_static_method_call(
                    class_name,
                    method_name,
                    evaluated_args,
                    context,
                    values,
                );
            }
            return eval_throw_method_access_error(
                &declaring_class,
                method_name,
                visibility,
                context,
                values,
            );
        }
    } else if eval_native_static_magic_method_available(class_name, context, values)? {
        return eval_native_magic_static_method_call(
            class_name,
            method_name,
            evaluated_args,
            context,
            values,
        );
    }
    eval_native_static_method_with_evaluated_args_unchecked_bridge_scope(
        class_name,
        method_name,
        evaluated_args,
        resolved_bridge_scope.as_deref(),
        called_class_scope,
        context,
        values,
    )
}

/// Calls one generated/AOT static method without enforcing member visibility.
pub(super) fn eval_native_static_method_with_evaluated_args_unchecked(
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_native_static_method_with_evaluated_args_unchecked_bridge_scope(
        class_name,
        method_name,
        evaluated_args,
        None,
        None,
        context,
        values,
    )
}

/// Calls one generated/AOT static method without visibility checks using an optional bridge scope.
pub(in crate::interpreter) fn eval_native_static_method_with_evaluated_args_unchecked_bridge_scope(
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    bridge_scope: Option<&str>,
    called_class_scope: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_native_static_method_with_evaluated_args_unchecked_bridge_scope_with_ref_mode(
        class_name,
        method_name,
        evaluated_args,
        bridge_scope,
        called_class_scope,
        EvalByRefBindingMode::RequireTarget,
        context,
        values,
    )
}

/// Calls one generated/AOT static method for `call_user_func()` by-value by-ref degradation.
pub(in crate::interpreter) fn eval_native_static_method_with_evaluated_args_for_call_user_func_unchecked_bridge_scope(
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    bridge_scope: Option<&str>,
    called_class_scope: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let signature_owner = bridge_scope.unwrap_or(class_name);
    let callable_name = format!("{}::{}", signature_owner.trim_start_matches('\\'), method_name);
    eval_native_static_method_with_evaluated_args_unchecked_bridge_scope_with_ref_mode(
        class_name,
        method_name,
        evaluated_args,
        bridge_scope,
        called_class_scope,
        EvalByRefBindingMode::WarnByValue {
            callable_name: &callable_name,
        },
        context,
        values,
    )
}

/// Calls one generated/AOT static method with a selected by-reference binding mode.
pub(super) fn eval_native_static_method_with_evaluated_args_unchecked_bridge_scope_with_ref_mode(
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    bridge_scope: Option<&str>,
    called_class_scope: Option<&str>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let signature_owner = bridge_scope.unwrap_or(class_name);
    // PHP names the declaring class in a return-type diagnostic, not the called subclass.
    let callee = format!("{}::{}", signature_owner.trim_start_matches('\\'), method_name);
    let signature = tokenizer_native_binding_signature(signature_owner, method_name,
        context.native_static_method_signature(signature_owner, method_name));
    let return_type = signature.as_ref().and_then(|signature| signature.return_type().cloned());
    let mut bound_args =
        bind_native_callable_bound_args_with_mode(signature, evaluated_args, Some(&callee), by_ref_mode, context, values)?;
    let normalized = normalize_tokenizer_native_arguments(
        signature_owner, method_name, &mut bound_args, context, values);
    let result = with_runtime_owners(&bound_args, || {
        let result = (|| {
            normalized?;
            if let Some(result) = eval_tokenizer_static_method(signature_owner, method_name,
                called_class_scope.unwrap_or(class_name), &native_bound_arg_values(&bound_args),
                context, values) {
                return result;
            }
            if let Some(scope) = bridge_scope {
                eval_native_static_method_call_with_scope(
                    scope,
                    called_class_scope,
                    class_name,
                    method_name,
                    native_bound_arg_values(&bound_args),
                    context,
                    values,
                )
            } else {
                values.static_method_call(class_name, method_name, native_bound_arg_values(&bound_args))
            }
        })();
        let writeback = write_back_native_callable_ref_args(&bound_args, context, values);
        let result = match (result, writeback) {
            (Ok(result), Err(status)) => {
                let _ = release_expr_result(result, context, values);
                Err(status)
            }
            (Err(status), _) => Err(status),
            (Ok(result), Ok(())) => eval_declared_native_return_value(
                Some(&callee),
                return_type.as_ref(),
                Some(signature_owner),
                called_class_scope.or(Some(class_name)),
                result,
                context,
                values,
            ),
        };
        result
    });
    finish_native_bound_call(result, &bound_args, context, values)
}

/// Returns whether a generated/AOT class has an instance `__call()` fallback.
pub(super) fn eval_native_instance_magic_method_available(
    class_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    Ok(eval_aot_method_dispatch_metadata_in_hierarchy(class_name, "__call", context, values)?
        .is_some_and(|(_, _, is_static, is_abstract)| !is_static && !is_abstract))
}

/// Returns whether a generated/AOT class has a static `__callStatic()` fallback.
pub(super) fn eval_native_static_magic_method_available(
    class_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    Ok(
        eval_aot_method_dispatch_metadata_in_hierarchy(
            class_name,
            "__callStatic",
            context,
            values,
        )?
        .is_some_and(|(_, _, is_static, is_abstract)| is_static && !is_abstract),
    )
}

/// Dispatches a missing or inaccessible generated/AOT instance method through `__call()`.
pub(in crate::interpreter) fn eval_native_magic_instance_method_call(
    object: RuntimeCellHandle,
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let magic_args = eval_magic_call_args(method_name, evaluated_args, values)?;
    let owners: Vec<_> = magic_args.iter().map(|argument| argument.value).collect();
    let result = with_runtime_owners(&owners, || {
        eval_native_method_with_evaluated_args_unchecked(
            object,
            class_name,
            "__call",
            magic_args,
            context,
            values,
        )
    });
    finish_synthesized_method_arguments(result, owners, context, values)
}

/// Dispatches a missing or inaccessible generated/AOT static method through `__callStatic()`.
pub(in crate::interpreter) fn eval_native_magic_static_method_call(
    class_name: &str,
    method_name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let magic_args = eval_magic_call_args(method_name, evaluated_args, values)?;
    let owners: Vec<_> = magic_args.iter().map(|argument| argument.value).collect();
    let result = with_runtime_owners(&owners, || {
        eval_native_static_method_with_evaluated_args_unchecked(
            class_name,
            "__callStatic",
            magic_args,
            context,
            values,
        )
    });
    finish_synthesized_method_arguments(result, owners, context, values)
}
