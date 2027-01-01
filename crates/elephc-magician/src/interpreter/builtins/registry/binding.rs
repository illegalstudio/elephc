//! Purpose:
//! Named and spread argument binding for builtin calls.
//!
//! Called from:
//! - `crate::interpreter::builtins::registry` re-exports.
//!
//! Key details:
//! - Helpers are scoped to the eval interpreter and operate on already parsed
//!   EvalIR call metadata or evaluated runtime-cell handles.

use super::*;

/// Evaluates a direct PHP-visible builtin call with named or spread arguments.
pub(in crate::interpreter) fn eval_builtin_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    // Value parameters need no writable target. Evaluating their values directly also
    // retires computed receivers and keys instead of stranding them in borrowed metadata.
    let value_only = eval_declared_builtin_spec(name).is_some_and(|spec| !spec.source_arguments)
        && elephc_builtin_contract::lookup(name)
            .is_some_and(|contract| contract.params.iter().all(|parameter| !parameter.by_ref));
    let result = if value_only || eval_builtin_uses_owned_arguments(name) {
        eval_owned_builtin_call(name, args, false, context, scope, values)
    } else {
        with_eval_call_arguments(args, context, scope, values, |arguments, context, scope, values| {
            eval_bound_builtin_call_from_scope(name, arguments, Some(scope), context, values)
        })
    };
    if result.is_ok() && name.eq_ignore_ascii_case("define") {
        eval_note_defined_built_string(args, context, values)?;
    }
    result
}

/// Records, after `define(NAME, value)`, a string value the argument built at run time
/// (anything but a literal or a constant read), which php-src keeps refcounted; it decides
/// whether a parameter default reading the constant is cached
/// (`eval_result_is_refcounted`).
fn eval_note_defined_built_string(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let [name, value, ..] = args else { return Ok(()) };
    let EvalExpr::Const(EvalConst::String(constant_name)) = name.value() else { return Ok(()) };
    if matches!(
        value.value(),
        EvalExpr::Const(_) | EvalExpr::ConstFetch(_) | EvalExpr::NamespacedConstFetch { .. } | EvalExpr::ClassConstantFetch { .. }
    ) {
        return Ok(());
    }
    let Some(stored) = context.constant(constant_name) else { return Ok(()) };
    if values.type_tag(stored)? == EVAL_TAG_STRING {
        context.record_built_constant(constant_name);
    }
    Ok(())
}

/// Invokes borrowed source arguments and releases only defaults allocated during named binding.
pub(in crate::interpreter) fn eval_bound_builtin_call(
    name: &str,
    arguments: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_bound_builtin_call_from_scope(name, arguments, None, context, values)
}

/// Retains the caller's lexical scope when a direct builtin consumes callback values.
fn eval_bound_builtin_call_from_scope(
    name: &str,
    mut arguments: Vec<EvaluatedCallArg>,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    for argument in &mut arguments { argument.value = argument.value.borrowed(); }
    refuse_unknown_variadic_names(name, &arguments, context, values)?;
    let bound = bind_evaluated_builtin_args(name, arguments, values)?;
    let result = eval_builtin_with_values_from_scope(name, &bound, lexical_scope, context, values)
        .and_then(|result| result.ok_or(EvalStatus::UnsupportedConstruct));
    finish_eval_argument_values(result, bound, context, values)
}

/// Throws PHP's `ArgumentCountError` when a variadic builtin receives a name none of its fixed
/// parameters has: internal variadics collect positional arguments only.
pub(super) fn refuse_unknown_variadic_names(
    name: &str,
    arguments: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    // These two forward unknown names to the callable they invoke.
    if matches!(name, "call_user_func" | "forward_static_call") {
        return Ok(());
    }
    let variadic = elephc_builtin_contract::lookup(name)
        .is_some_and(|contract| contract.variadic.is_some());
    let unknown = |argument: &EvaluatedCallArg| {
        argument.name.as_deref().is_some_and(|given| {
            !eval_builtin_param_names(name).is_some_and(|params| params.contains(&given))
        })
    };
    if variadic && arguments.iter().any(unknown) {
        return crate::interpreter::throwables::eval_throw_argument_count_error(
            &format!("{name}() does not accept unknown named parameters"),
            context,
            values,
        );
    }
    Ok(())
}

/// Binds evaluated builtin arguments to PHP parameter order when names are used.
pub(in crate::interpreter) fn bind_evaluated_builtin_args(
    name: &str,
    evaluated_args: Vec<EvaluatedCallArg>,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    bind_builtin_arguments(name, evaluated_args, values, None)
}

/// Applies the same builtin parameter planner while tracking defaults created for named gaps.
pub(super) fn bind_builtin_arguments(
    name: &str, evaluated_args: Vec<EvaluatedCallArg>, values: &mut impl RuntimeValueOps,
    owners: Option<&mut Vec<RuntimeCellHandle>>,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    if evaluated_args.iter().all(|arg| arg.name.is_none()) {
        return Ok(evaluated_args.into_iter().map(|arg| arg.value).collect());
    }

    let params = eval_builtin_param_names(name).ok_or(EvalStatus::RuntimeFatal)?;
    let mut bound_args = vec![None; params.len()];
    let mut next_positional = 0;

    for arg in evaluated_args {
        if let Some(name) = arg.name {
            bind_builtin_named_arg(params, &mut bound_args, &name, arg.value)?;
        } else {
            bind_dynamic_positional_arg(&mut bound_args, &mut next_positional, arg.value)?;
        }
    }

    collect_builtin_arguments(name, bound_args, values, owners)
}

/// Binds one named builtin-call value to the matching PHP parameter slot.
pub(in crate::interpreter) fn bind_builtin_named_arg(
    params: &[&str],
    bound_args: &mut [Option<RuntimeCellHandle>],
    name: &str,
    value: RuntimeCellHandle,
) -> Result<(), EvalStatus> {
    let Some(param_index) = params.iter().position(|param| *param == name) else {
        return Err(EvalStatus::RuntimeFatal);
    };
    if bound_args[param_index].is_some() {
        return Err(EvalStatus::RuntimeFatal);
    }
    bound_args[param_index] = Some(value);
    Ok(())
}

/// Materializes named-call gaps and optionally transfers each new default to call-boundary cleanup.
fn collect_builtin_arguments(
    name: &str, bound_args: Vec<Option<RuntimeCellHandle>>, values: &mut impl RuntimeValueOps,
    owners: Option<&mut Vec<RuntimeCellHandle>>,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    if !bound_args.iter().any(Option::is_some) {
        return Ok(Vec::new());
    }

    let shape = eval_builtin_signature_shape(name).ok_or(EvalStatus::RuntimeFatal)?;
    let last_index = bound_args
        .iter()
        .rposition(Option::is_some)
        .expect("non-empty bound args has a last supplied arg");
    let mut args = Vec::with_capacity(last_index + 1);
    let mut defaults = Vec::new();

    let result = (|| {
        for (index, arg) in bound_args.into_iter().take(last_index + 1).enumerate() {
            if let Some(value) = arg {
                args.push(value);
            } else if index >= shape.required_param_count {
                let value = eval_builtin_default_arg(name, index, values)?;
                defaults.push(value);
                args.push(value);
            } else {
                return Err(EvalStatus::RuntimeFatal);
            }
        }
        Ok(())
    })();
    if let Err(status) = result {
        for value in defaults { let _ = values.release(value); }
        return Err(status);
    }

    if let Some(owners) = owners { owners.extend(defaults); }

    Ok(args)
}

/// Materializes one builtin default argument as a runtime cell.
fn eval_builtin_default_arg(
    name: &str,
    index: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match eval_builtin_default_value(name, index).ok_or(EvalStatus::RuntimeFatal)? {
        // Only explicit defaults can fill a hole preceding a named argument.
        EvalBuiltinDefaultValue::Unknown => Err(EvalStatus::RuntimeFatal),
        EvalBuiltinDefaultValue::Null => values.null(),
        EvalBuiltinDefaultValue::Bool(value) => values.bool_value(value),
        EvalBuiltinDefaultValue::Int(value) => values.int(value),
        EvalBuiltinDefaultValue::Float(value) => values.float(value),
        EvalBuiltinDefaultValue::String(value) => values.string(value),
        EvalBuiltinDefaultValue::EmptyArray => values.array_new(0),
        EvalBuiltinDefaultValue::ClassConstant { class, name } => values
            .class_constant_get(class, name)?
            .ok_or(EvalStatus::RuntimeFatal),
    }
}

/// Returns PHP parameter names for builtin calls implemented by eval.
pub(in crate::interpreter) fn eval_builtin_param_names(
    name: &str,
) -> Option<&'static [&'static str]> {
    if let Some(params) = eval_declared_builtin_param_names(name) {
        return Some(params);
    }

    None
}

/// Selects shared runtime builtins and callback wrappers that own their argument values through invocation.
pub(in crate::interpreter) fn eval_builtin_uses_owned_arguments(name: &str) -> bool {
    eval_declared_builtin_spec(name).is_some_and(|spec|
        spec.runtime_builtin.is_some_and(|id| id.is_mbstring())
            || matches!(spec.name, "call_user_func" | "call_user_func_array" | "forward_static_call"
                | "forward_static_call_array" | "var_dump"
                | "bin2hex" | "header" | "ob_start"))
}
