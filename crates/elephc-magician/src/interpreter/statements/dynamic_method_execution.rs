//! Purpose:
//! Executes eval-declared instance and static methods from prepared argument values.
//!
//! Called from:
//! - Method dispatch and callable invocation after target resolution.
//!
//! Key details:
//! - Called-class scope, reference modes, positional extraction, and writeback stay paired.

use super::*;
use elephc_memoir::runtime_owners::{CleanupErrorPolicy, ReleaseOrder};
use crate::runtime_hooks::owner_frames::{
    ResultErrorPrecedence, RuntimeOwnerSlot, StagedRuntimeOwners, finish_runtime_result,
    with_runtime_owners, with_runtime_scope_owners,
};

/// Pins the receiver and consumes the fresh operands synthesized by the caller.
pub(in crate::interpreter) fn eval_dynamic_method_with_owned_values(
    class_name: &str, called_class_name: &str, method: &EvalClassMethod,
    object: RuntimeCellHandle, arguments: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_dynamic_method_with_staged_values(
        class_name, called_class_name, method, object, context, values, |_, owners| {
            for argument in &arguments { owners.stage(argument.value); }
            Ok(arguments)
        },
    )
}

/// Collects temporary callback arguments under a published owner frame before invoking the method.
pub(in crate::interpreter) fn eval_dynamic_method_with_staged_values<V: RuntimeValueOps>(
    class_name: &str, called_class_name: &str, method: &EvalClassMethod,
    object: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut V,
    prepare: impl FnOnce(&mut V, &StagedRuntimeOwners) -> Result<Vec<EvaluatedCallArg>, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let receiver = RuntimeOwnerSlot::empty();
    let owners = StagedRuntimeOwners::default();
    with_runtime_owners(&(&receiver, &owners), || {
        let result = (|| {
            let mut arguments = prepare(values, &owners)?;
            receiver.publish(values.retain(object.borrowed())?);
            for argument in &mut arguments { argument.value = argument.value.borrowed(); }
            let result = eval_dynamic_method_with_values(
                class_name, called_class_name, method, receiver.borrowed(), arguments, context, values,
            )?;
            promote_borrowed_result(result, values)
        })();
        finish_runtime_result(
            result,
            ResultErrorPrecedence::Operation,
            &mut (context, values),
            |(context, values)| {
                let arguments = owners.release_with_policy(
                    ReleaseOrder::Reverse, CleanupErrorPolicy::First,
                    |cell| release_expr_result(cell, context, *values),
                );
                let receiver = receiver.take_optional().map_or(Ok(()), |cell| {
                    release_expr_result(cell, context, *values)
                });
                arguments.and(receiver)
            },
            |(context, values), result| release_expr_result(result, context, *values),
        )
    })
}

/// Executes one eval-declared class method with `$this` bound in method scope.
pub(in crate::interpreter) fn eval_dynamic_method_with_values(
    class_name: &str,
    called_class_name: &str,
    method: &EvalClassMethod,
    object: RuntimeCellHandle,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_dynamic_method_with_values_and_ref_flags(
        class_name,
        called_class_name,
        method,
        object,
        method.parameter_is_by_ref(),
        evaluated_args,
        context,
        values,
    )
}

/// Executes one eval-declared class method with caller-selected by-ref binding flags.
pub(in crate::interpreter) fn eval_dynamic_method_with_values_and_ref_flags(
    class_name: &str,
    called_class_name: &str,
    method: &EvalClassMethod,
    object: RuntimeCellHandle,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_dynamic_method_with_values_and_ref_mode(
        class_name,
        called_class_name,
        method,
        object,
        parameter_is_by_ref,
        evaluated_args,
        EvalByRefBindingMode::RequireTarget,
        context,
        values,
    )
}

/// Executes one eval-declared class method with caller-selected by-ref mode.
pub(in crate::interpreter) fn eval_dynamic_method_with_values_and_ref_mode(
    class_name: &str,
    called_class_name: &str,
    method: &EvalClassMethod,
    object: RuntimeCellHandle,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let specialized = specialize_generic_method(class_name, method, &evaluated_args, context, values)?;
    let method = &specialized;
    let qualified_method_name =
        format!("{}::{}", class_name.trim_start_matches('\\'), method.name());
    let static_names = static_var_names(method.body());
    context.push_function(qualified_method_name.clone());
    context.push_class_scope(class_name.to_string());
    context.push_called_class_scope(called_class_name.to_string());
    context.push_method_magic_scope(class_name, method);
    let binding = match bind_evaluated_function_args_with_ref_mode(
        &qualified_method_name,
        &qualified_method_name,
        method.params(),
        method.parameter_types(),
        method.parameter_defaults(),
        parameter_is_by_ref,
        method.parameter_is_variadic(),
        evaluated_args,
        by_ref_mode,
        context,
        values,
    ) {
        Ok(args) => args,
        Err(status) => {
            context.pop_magic_scope();
            context.pop_called_class_scope();
            context.pop_class_scope();
            context.pop_function();
            return Err(status);
        }
    };
    let BoundEvalFunctionArgs {
        params: binding_params,
        parameter_is_by_ref: binding_by_ref,
        args: evaluated_args,
        mut frame,
    } = binding;
    let mut method_scope = ElephcEvalScope::new();
    method_scope.set("this", object, ScopeCellOwnership::Borrowed);
    let scope_parameter_is_by_ref =
        method_scope_parameter_ref_flags(&binding_by_ref, &evaluated_args, by_ref_mode);
    let binding_result = bind_method_scope_args(
        &mut method_scope,
        &binding_params,
        &scope_parameter_is_by_ref,
        &evaluated_args,
        context,
        values,
    );
    frame.bind_scope(&method_scope);
    frame.set_sensitive_parameters(method.parameter_attributes(), method.parameter_is_variadic());
    context.push_function_args_with_backtrace(
        frame,
        Some(class_name.trim_start_matches('\\').to_string()),
        Some(object),
        false,
    );
    // Argument binding above used the caller's mode; the body and its return coercion run under
    // the mode of the fragment that declared this method.
    let caller_strict_types = context.strict_types();
    context.set_strict_types(method.strict_types());
    let result = with_runtime_owners(&evaluated_args, || {
        with_runtime_scope_owners(&mut method_scope, |scope| {
            binding_result.and_then(|()| execute_statements(method.body(), context, scope, values))
        })
    });
    let (persist_result, writeback_result) = with_runtime_owners(
        &(&evaluated_args, result.as_ref().ok()),
        || {
            with_runtime_scope_owners(&mut method_scope, |scope| {
                let persist_result = persist_static_locals(
                    context,
                    &qualified_method_name,
                    &static_names,
                    scope,
                    values,
                );
                let writeback_result = write_back_method_ref_args(
                    method.params(),
                    &evaluated_args,
                    scope,
                    context,
                    values,
                );
                (persist_result, writeback_result)
            })
        },
    );
    let return_result = match (persist_result, writeback_result, result) {
        (Err(status), _, _) | (_, Err(status), _) | (_, _, Err(status)) => Err(status),
        (Ok(()), Ok(()), Ok(control)) => {
            with_runtime_scope_owners(&mut method_scope, |_scope| {
                eval_declared_return_control_value(
                    &qualified_method_name,
                    method.return_type(),
                    Some(class_name),
                    Some(called_class_name),
                    control,
                    context,
                    values,
                )
            })
        }
    };
    context.set_strict_types(caller_strict_types);
    let return_result = retain_static_local_return(
        return_result,
        &static_names,
        &method_scope,
        values,
    );
    let return_result = release_function_args(return_result, context, values);
    context.pop_magic_scope();
    context.pop_called_class_scope();
    context.pop_class_scope();
    let return_result = finish_activation_scope(&mut method_scope, return_result, context, values);
    let return_result = finish_native_bound_call(return_result, &evaluated_args, context, values);
    context.pop_function();
    return_result
}

/// Executes one eval-declared static class method without binding `$this`.
pub(in crate::interpreter) fn eval_dynamic_static_method_with_values(
    class_name: &str,
    called_class_name: &str,
    method: &EvalClassMethod,
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_dynamic_static_method_with_values_and_ref_flags(
        class_name,
        called_class_name,
        method,
        method.parameter_is_by_ref(),
        evaluated_args,
        context,
        values,
    )
}

/// Executes one eval-declared static method with caller-selected by-ref binding flags.
pub(in crate::interpreter) fn eval_dynamic_static_method_with_values_and_ref_flags(
    class_name: &str,
    called_class_name: &str,
    method: &EvalClassMethod,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_dynamic_static_method_with_values_and_ref_mode(
        class_name,
        called_class_name,
        method,
        parameter_is_by_ref,
        evaluated_args,
        EvalByRefBindingMode::RequireTarget,
        context,
        values,
    )
}

/// Executes one eval-declared static method with caller-selected by-ref mode.
pub(in crate::interpreter) fn eval_dynamic_static_method_with_values_and_ref_mode(
    class_name: &str,
    called_class_name: &str,
    method: &EvalClassMethod,
    parameter_is_by_ref: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let specialized = specialize_generic_method(class_name, method, &evaluated_args, context, values)?;
    let method = &specialized;
    let qualified_method_name =
        format!("{}::{}", class_name.trim_start_matches('\\'), method.name());
    let static_names = static_var_names(method.body());
    context.push_function(qualified_method_name.clone());
    context.push_class_scope(class_name.to_string());
    context.push_called_class_scope(called_class_name.to_string());
    context.push_method_magic_scope(class_name, method);
    let binding = match bind_evaluated_function_args_with_ref_mode(
        &qualified_method_name,
        &qualified_method_name,
        method.params(),
        method.parameter_types(),
        method.parameter_defaults(),
        parameter_is_by_ref,
        method.parameter_is_variadic(),
        evaluated_args,
        by_ref_mode,
        context,
        values,
    ) {
        Ok(args) => args,
        Err(status) => {
            context.pop_magic_scope();
            context.pop_called_class_scope();
            context.pop_class_scope();
            context.pop_function();
            return Err(status);
        }
    };
    let BoundEvalFunctionArgs {
        params: binding_params,
        parameter_is_by_ref: binding_by_ref,
        args: evaluated_args,
        mut frame,
    } = binding;
    let mut method_scope = ElephcEvalScope::new();
    let scope_parameter_is_by_ref =
        method_scope_parameter_ref_flags(&binding_by_ref, &evaluated_args, by_ref_mode);
    let binding_result = bind_method_scope_args(
        &mut method_scope,
        &binding_params,
        &scope_parameter_is_by_ref,
        &evaluated_args,
        context,
        values,
    );
    frame.bind_scope(&method_scope);
    frame.set_sensitive_parameters(method.parameter_attributes(), method.parameter_is_variadic());
    context.push_function_args_with_backtrace(
        frame,
        Some(class_name.trim_start_matches('\\').to_string()),
        None,
        true,
    );
    // Argument binding above used the caller's mode; the body and its return coercion run under
    // the mode of the fragment that declared this method.
    let caller_strict_types = context.strict_types();
    context.set_strict_types(method.strict_types());
    let result = with_runtime_owners(&evaluated_args, || {
        with_runtime_scope_owners(&mut method_scope, |scope| {
            binding_result.and_then(|()| execute_statements(method.body(), context, scope, values))
        })
    });
    let (persist_result, writeback_result) = with_runtime_owners(
        &(&evaluated_args, result.as_ref().ok()),
        || {
            with_runtime_scope_owners(&mut method_scope, |scope| {
                let persist_result = persist_static_locals(
                    context,
                    &qualified_method_name,
                    &static_names,
                    scope,
                    values,
                );
                let writeback_result = write_back_method_ref_args(
                    method.params(),
                    &evaluated_args,
                    scope,
                    context,
                    values,
                );
                (persist_result, writeback_result)
            })
        },
    );
    let return_result = match (persist_result, writeback_result, result) {
        (Err(status), _, _) | (_, Err(status), _) | (_, _, Err(status)) => Err(status),
        (Ok(()), Ok(()), Ok(control)) => {
            with_runtime_scope_owners(&mut method_scope, |_scope| {
                eval_declared_return_control_value(
                    &qualified_method_name,
                    method.return_type(),
                    Some(class_name),
                    Some(called_class_name),
                    control,
                    context,
                    values,
                )
            })
        }
    };
    context.set_strict_types(caller_strict_types);
    let return_result = retain_static_local_return(
        return_result,
        &static_names,
        &method_scope,
        values,
    );
    let return_result = release_function_args(return_result, context, values);
    context.pop_magic_scope();
    context.pop_called_class_scope();
    context.pop_class_scope();
    let return_result = finish_activation_scope(&mut method_scope, return_result, context, values);
    let return_result = finish_native_bound_call(return_result, &evaluated_args, context, values);
    context.pop_function();
    return_result
}

/// Wraps positional method arguments into the shared dynamic-call binding shape.
pub(in crate::interpreter) fn positional_args(
    args: Vec<RuntimeCellHandle>,
) -> Vec<EvaluatedCallArg> {
    args.into_iter()
        .map(|value| EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value,
            ref_target: None,
        })
        .collect()
}

/// Extracts positional runtime values and rejects named args before runtime method dispatch.
pub(in crate::interpreter) fn positional_evaluated_arg_values(
    args: Vec<EvaluatedCallArg>,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    if args.iter().any(|arg| arg.name.is_some()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    Ok(args.into_iter().map(|arg| arg.value).collect())
}
