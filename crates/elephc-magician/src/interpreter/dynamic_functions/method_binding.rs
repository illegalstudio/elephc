//! Purpose:
//! Binds and coerces evaluated method arguments against eval signatures.
//!
//! Called from:
//! - Dynamic instance, static, closure, and reflected method invocation.
//!
//! Key details:
//! - Reference targets, scalar coercion, defaults, and object type checks stay aligned by index.
//! - Extra positional arguments to user-defined callables are evaluated but ignored like PHP.
//! - A parameter default's deprecation notices are raised on the first evaluation of its
//!   declaration site only, keyed by callable name and position.

use super::*;
use crate::context::EvalFunctionArgsFrame;

/// Bound arguments plus the activation metadata needed by PHP's `func_*` family.
pub(in crate::interpreter) struct BoundEvalFunctionArgs {
    pub(in crate::interpreter) params: Vec<String>,
    pub(in crate::interpreter) parameter_is_by_ref: Vec<bool>,
    pub(in crate::interpreter) args: Vec<BoundMethodArg>,
    pub(in crate::interpreter) frame: EvalFunctionArgsFrame,
}

/// Binds one eval-declared callable while retaining PHP's actual-argument frame.
///
/// `callee` is the PHP-visible name (`f`, `A::m`, a closure name) that a missing-argument
/// `ArgumentCountError` reports.
pub(in crate::interpreter) fn bind_evaluated_function_args_with_ref_mode(
    callee: &str,
    default_site: &str,
    params: &[String],
    parameter_types: &[Option<EvalParameterType>],
    parameter_defaults: &[Option<EvalExpr>],
    parameter_is_by_ref: &[bool],
    parameter_is_variadic: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<BoundEvalFunctionArgs, EvalStatus> {
    let source_variadic_index = parameter_is_variadic
        .iter()
        .position(|is_variadic| *is_variadic);
    let regular_count = source_variadic_index.unwrap_or(params.len());
    let regular_params = params[..regular_count].to_vec();
    let (actual_count, positional_surplus_count) = eval_actual_argument_shape(
        &regular_params,
        source_variadic_index.is_some(),
        &evaluated_args,
    )?;

    // Surplus arguments are activation metadata, never synthetic PHP parameters.
    // Retain their snapshot before binding can coerce or alias the source arguments.
    let mut surplus = Vec::with_capacity(positional_surplus_count);
    for arg in evaluated_args.iter().filter(|arg| source_variadic_index.is_none() && arg.name.is_none()).skip(regular_count) {
        match values.retain(arg.value) {
            Ok(value) => surplus.push(value),
            Err(status) => {
                for cell in surplus { let _ = eval_release_value(context, values, cell); }
                return Err(status);
            }
        }
    }
    let args = match bind_evaluated_method_args_with_ref_mode(
        callee,
        default_site,
        params,
        parameter_types,
        parameter_defaults,
        parameter_is_by_ref,
        parameter_is_variadic,
        evaluated_args,
        by_ref_mode,
        context,
        values,
    ) {
        Ok(args) => args,
        Err(status) => {
            for cell in surplus { let _ = eval_release_value(context, values, cell); }
            return Err(status);
        }
    };
    if let Some(index) = source_variadic_index {
        let snapshot = (|| {
            for position in 0..positional_surplus_count {
                let key = values.int(i64::try_from(position).map_err(|_| EvalStatus::RuntimeFatal)?)?;
                let value = values.array_get(args[index].value, key);
                let released = values.release(key);
                // Keep any successfully read owner in the cleanup list before propagating errors.
                if let Ok(value) = value { surplus.push(value); }
                value?;
                released?;
            }
            Ok(())
        })();
        if let Err(status) = snapshot {
            for cell in surplus { let _ = eval_release_value(context, values, cell); }
            let _ = release_native_bound_args(&args, context, values);
            return Err(status);
        }
    }

    Ok(BoundEvalFunctionArgs {
        params: params.to_vec(),
        parameter_is_by_ref: parameter_is_by_ref.to_vec(),
        args,
        frame: EvalFunctionArgsFrame::new(regular_params, actual_count, surplus),
    })
}

/// Releases the detached argument snapshot after preserving the callable's return owner.
pub(in crate::interpreter) fn release_function_args(
    result: Result<RuntimeCellHandle, EvalStatus>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let cells = context.pop_function_args();
    let mut released = Ok(());
    for cell in cells {
        let cleanup = eval_release_value(context, values, cell);
        if released.is_ok() { released = cleanup; }
    }
    match (result, released) {
        (Err(status), _) => Err(status),
        (Ok(value), Err(status)) => {
            let _ = eval_release_value(context, values, value);
            Err(status)
        }
        (Ok(value), Ok(())) => Ok(value),
    }
}

/// Computes PHP's `func_num_args()` count and positional surplus length before binding.
fn eval_actual_argument_shape(
    regular_params: &[String],
    has_source_variadic: bool,
    evaluated_args: &[EvaluatedCallArg],
) -> Result<(usize, usize), EvalStatus> {
    let mut next_positional = 0usize;
    let mut highest_regular = 0usize;
    let mut positional_surplus = 0usize;
    for arg in evaluated_args {
        if let Some(name) = arg.name.as_deref() {
            if let Some(position) = regular_params.iter().position(|param| param == name) {
                highest_regular = highest_regular.max(position + 1);
            } else if !has_source_variadic {
                return Err(EvalStatus::RuntimeFatal);
            }
            continue;
        }
        if next_positional < regular_params.len() {
            highest_regular = highest_regular.max(next_positional + 1);
            next_positional += 1;
        } else {
            positional_surplus += 1;
        }
    }
    Ok((highest_regular + positional_surplus, positional_surplus))
}

/// Binds evaluated method arguments using a selected by-reference target policy.
pub(in crate::interpreter) fn bind_evaluated_method_args_with_ref_mode(
    callee: &str,
    default_site: &str,
    params: &[String],
    parameter_types: &[Option<EvalParameterType>],
    parameter_defaults: &[Option<EvalExpr>],
    parameter_is_by_ref: &[bool],
    parameter_is_variadic: &[bool],
    evaluated_args: Vec<EvaluatedCallArg>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<BoundMethodArg>, EvalStatus> {
    // Caller operands keep their evaluation leases. Only defaults, coercions and collectors
    // created by this binder are released with the bound argument list.
    let mut evaluated_args = evaluated_args;
    for arg in &mut evaluated_args { arg.value = arg.value.borrowed(); }
    let mut bound_args = vec![None; params.len()];
    let binding_result = (|| {
        let variadic_index = parameter_is_variadic
            .iter()
            .position(|is_variadic| *is_variadic);
        let required_count =
            method_required_param_count(params.len(), parameter_defaults, parameter_is_variadic);
        let mut next_positional = 0;
        let mut next_variadic_index = 0_i64;
        let mut variadic_named_args = std::collections::HashSet::new();
        let mut staged_variadic = Vec::new();
        let passed = evaluated_args.len();
        let named_call = evaluated_args.iter().any(|arg| arg.name.is_some());

        if let Some(index) = variadic_index {
            let array = if evaluated_args_contain_named_variadic_values(
                params,
                variadic_index,
                &evaluated_args,
            ) {
                values.assoc_new(evaluated_args.len())?
            } else {
                values.array_new(evaluated_args.len())?
            };
            bound_args[index] = Some(BoundMethodArg {
                value: array,
                ref_target: None,
                variadic_ref_targets: Vec::new(),
            });
        }

        for arg in evaluated_args {
            if let Some(name) = arg.name {
                bind_dynamic_named_method_arg(
                    params,
                    parameter_is_by_ref,
                    variadic_index,
                    next_variadic_index,
                    &mut bound_args,
                    &mut staged_variadic,
                    &name,
                    arg.value,
                    arg.ref_target,
                    by_ref_mode,
                    &mut variadic_named_args,
                    values,
                )?;
            } else {
                bind_dynamic_positional_method_arg(
                    params,
                    &mut bound_args,
                    &mut staged_variadic,
                    parameter_is_by_ref,
                    variadic_index,
                    &mut next_positional,
                    &mut next_variadic_index,
                    arg.value,
                    arg.ref_target,
                    by_ref_mode,
                    values,
                )?;
            }
        }

        for (position, value) in bound_args.iter_mut().enumerate() {
            if Some(position) == variadic_index {
                continue;
            }
            if value.is_none() {
                if position < required_count {
                    let message = missing_argument_message(
                        callee,
                        named_call.then(|| (position, params[position].as_str())),
                        passed,
                        required_count,
                        variadic_index.unwrap_or(params.len()),
                    );
                    return eval_throw_argument_count_error(&message, context, values);
                }
                let Some(Some(default)) = parameter_defaults.get(position) else {
                    return Err(EvalStatus::RuntimeFatal);
                };
                *value = Some(BoundMethodArg {
                    value: eval_method_parameter_default_at(
                        default,
                        &format!("{default_site}#{position}"),
                        context,
                        values,
                    )?,
                    ref_target: None,
                    variadic_ref_targets: Vec::new(),
                });
            }
            if let Some(param_type) = parameter_types.get(position).and_then(Option::as_ref) {
                let bound = value.as_mut().ok_or(EvalStatus::RuntimeFatal)?;
                let previous = bound.value;
                eval_reject_null_object_argument(callee, position + 1, Some(&params[position]),
                    param_type, previous, context, values)?;
                bound.value = eval_method_parameter_bound_value(
                    param_type,
                    previous,
                    position,
                    params.get(position).map(String::as_str).unwrap_or_default(),
                    context,
                    values,
                )?;
                if bound.value != previous { release_expr_result(previous, context, values)?; }
            }
        }
        bind_dynamic_variadic_args(callee, parameter_types, variadic_index, staged_variadic,
            &mut bound_args, context, values)?;

        Ok(())
    })();
    if let Err(status) = binding_result {
        let prepared = bound_args.into_iter().flatten().collect::<Vec<_>>();
        let _ = release_native_bound_args(&prepared, context, values);
        return Err(status);
    }
    bound_args.into_iter().collect::<Option<Vec<_>>>().ok_or(EvalStatus::RuntimeFatal)
}

/// Words PHP's `ArgumentCountError` for a user callable missing a required argument.
///
/// A named call names the first unbound slot (`f(): Argument #1 ($a) not passed`); a positional
/// call reports the counts. PHP's positional message also says where the call was made
/// (`0 passed in <file> on line <n> and exactly 1 expected`), but eval tracks no line for a
/// running statement, so this uses the form PHP itself prints when no userland caller frame
/// exists (`0 passed and exactly 1 expected`, as for an `array_map` callback).
pub(super) fn missing_argument_message(
    callee: &str,
    named_hole: Option<(usize, &str)>,
    passed: usize,
    required: usize,
    regular: usize,
) -> String {
    if let Some((position, param)) = named_hole {
        return format!("{callee}(): Argument #{} (${param}) not passed", position + 1);
    }
    let kind = if required == regular { "exactly" } else { "at least" };
    format!("Too few arguments to function {callee}(), {passed} passed and {kind} {required} expected")
}

/// Returns the minimum argument count for a PHP method signature.
fn method_required_param_count(
    param_count: usize,
    defaults: &[Option<EvalExpr>],
    variadics: &[bool],
) -> usize {
    let fixed_count = variadics
        .iter()
        .position(|is_variadic| *is_variadic)
        .unwrap_or(param_count);
    (0..fixed_count)
        .rfind(|position| !defaults.get(*position).is_some_and(Option::is_some))
        .map_or(0, |position| position + 1)
}

/// Returns true when evaluated args contain named values captured by a variadic parameter.
fn evaluated_args_contain_named_variadic_values(
    params: &[String],
    variadic_index: Option<usize>,
    evaluated_args: &[EvaluatedCallArg],
) -> bool {
    let Some(variadic_index) = variadic_index else {
        return false;
    };
    evaluated_args.iter().any(|arg| {
        arg.name.as_ref().is_some_and(|name| {
            regular_method_param_index(params, Some(variadic_index), name).is_none()
        })
    })
}

/// Binds one positional method argument to a fixed parameter or variadic array.
fn bind_dynamic_positional_method_arg(
    params: &[String],
    bound_args: &mut [Option<BoundMethodArg>],
    staged: &mut Vec<(usize, EvaluatedCallArg)>,
    parameter_is_by_ref: &[bool],
    variadic_index: Option<usize>,
    next_positional: &mut usize,
    next_variadic_index: &mut i64,
    value: RuntimeCellHandle,
    ref_target: Option<EvalReferenceTarget>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if variadic_index.is_some_and(|index| *next_positional >= index) {
        let argument_number = variadic_index
            .and_then(|index| {
                usize::try_from(*next_variadic_index)
                    .ok()
                    .and_then(|offset| index.checked_add(offset))
            })
            .and_then(|index| index.checked_add(1))
            .ok_or(EvalStatus::RuntimeFatal)?;
        let following_index = next_variadic_index
            .checked_add(1)
            .ok_or(EvalStatus::RuntimeFatal)?;
        let ref_target = method_parameter_ref_target(
            params,
            parameter_is_by_ref,
            variadic_index,
            argument_number,
            ref_target,
            by_ref_mode,
            values,
        )?;
        *next_variadic_index = following_index;
        staged.push((argument_number, EvaluatedCallArg { evaluation_owner: None, name: None, value, ref_target }));
        return Ok(());
    }
    let param_index = *next_positional;
    if param_index >= bound_args.len() {
        // A SURPLUS positional argument. php accepts it for a user function, method or closure --
        // it binds to no parameter and is reachable only through `func_get_args()`, which is the
        // entire reason that function exists. Refusing it here made every variadic-by-convention
        // call a fatal, and made the argument-introspection trio unreachable even once it was
        // implemented. A builtin is different: php raises ArgumentCountError there, and that path
        // does not come through here.
        *next_positional = param_index
            .checked_add(1)
            .ok_or(EvalStatus::RuntimeFatal)?;
        return Ok(());
    }
    if bound_args[param_index].is_some() {
        // Still a fatal: the same parameter filled twice, positionally and by name.
        return Err(EvalStatus::RuntimeFatal);
    }
    let ref_target = method_parameter_ref_target(
        params,
        parameter_is_by_ref,
        Some(param_index),
        param_index + 1,
        ref_target,
        by_ref_mode,
        values,
    )?;
    bound_args[param_index] = Some(BoundMethodArg {
        value,
        ref_target,
        variadic_ref_targets: Vec::new(),
    });
    *next_positional += 1;
    Ok(())
}

/// Binds one named method argument to a fixed parameter or variadic array.
fn bind_dynamic_named_method_arg(
    params: &[String],
    parameter_is_by_ref: &[bool],
    variadic_index: Option<usize>,
    next_variadic_index: i64,
    bound_args: &mut [Option<BoundMethodArg>],
    staged: &mut Vec<(usize, EvaluatedCallArg)>,
    name: &str,
    value: RuntimeCellHandle,
    ref_target: Option<EvalReferenceTarget>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    variadic_named_args: &mut std::collections::HashSet<String>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if let Some(param_index) = regular_method_param_index(params, variadic_index, name) {
        if bound_args[param_index].is_some() {
            return Err(EvalStatus::RuntimeFatal);
        }
        let ref_target = method_parameter_ref_target(
            params,
            parameter_is_by_ref,
            Some(param_index),
            param_index + 1,
            ref_target,
            by_ref_mode,
            values,
        )?;
        bound_args[param_index] = Some(BoundMethodArg {
            value,
            ref_target,
            variadic_ref_targets: Vec::new(),
        });
        return Ok(());
    }
    if variadic_index.is_none() || !variadic_named_args.insert(name.to_string()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let argument_number = variadic_index
        .and_then(|index| usize::try_from(next_variadic_index).ok().and_then(|tail| index.checked_add(tail)))
        .and_then(|index| index.checked_add(1)).ok_or(EvalStatus::RuntimeFatal)?;
    let ref_target = method_parameter_ref_target(
        params,
        parameter_is_by_ref,
        variadic_index,
        argument_number,
        ref_target,
        by_ref_mode,
        values,
    )?;
    staged.push((argument_number, EvaluatedCallArg { evaluation_owner: None, name: Some(name.to_string()), value, ref_target }));
    Ok(())
}

/// Returns the caller writeback target required by a by-reference method parameter.
fn method_parameter_ref_target(
    params: &[String],
    parameter_is_by_ref: &[bool],
    param_index: Option<usize>,
    argument_number: usize,
    ref_target: Option<EvalReferenceTarget>,
    by_ref_mode: EvalByRefBindingMode<'_>,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<EvalReferenceTarget>, EvalStatus> {
    let Some(param_index) = param_index else {
        return Ok(None);
    };
    if !parameter_is_by_ref
        .get(param_index)
        .copied()
        .unwrap_or(false)
    {
        return Ok(None);
    }
    if let Some(ref_target) = ref_target {
        return Ok(Some(ref_target));
    }
    match by_ref_mode {
        EvalByRefBindingMode::RequireTarget => Err(EvalStatus::RuntimeFatal),
        EvalByRefBindingMode::WarnByValue { callable_name } => {
            let param_name = params
                .get(param_index)
                .map(String::as_str)
                .unwrap_or("arg");
            values.warning(&format!(
                "{callable_name}(): Argument #{} (${param_name}) must be passed by reference, value given",
                argument_number
            ))?;
            Ok(None)
        }
    }
}

/// Returns the by-reference flags that should be installed into the callee scope.
pub(in crate::interpreter) fn method_scope_parameter_ref_flags(
    parameter_is_by_ref: &[bool],
    bound_args: &[BoundMethodArg],
    by_ref_mode: EvalByRefBindingMode<'_>,
) -> Vec<bool> {
    if matches!(by_ref_mode, EvalByRefBindingMode::RequireTarget) {
        return parameter_is_by_ref.to_vec();
    }
    parameter_is_by_ref
        .iter()
        .enumerate()
        .map(|(position, is_by_ref)| {
            *is_by_ref
                && bound_args.get(position).is_some_and(|arg| {
                    arg.ref_target.is_some() || !arg.variadic_ref_targets.is_empty()
                })
        })
        .collect()
}

/// Validates staged caller borrows after fixed parameters, then inserts each tail exactly once.
fn bind_dynamic_variadic_args(
    callee: &str,
    parameter_types: &[Option<EvalParameterType>],
    variadic_index: Option<usize>,
    staged: Vec<(usize, EvaluatedCallArg)>,
    bound_args: &mut [Option<BoundMethodArg>],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for (number, arg) in staged {
        let index = variadic_index.ok_or(EvalStatus::RuntimeFatal)?;
        let original = arg.value;
        let value = if let Some(param_type) = parameter_types.get(index).and_then(Option::as_ref) {
            eval_reject_null_object_argument(
                callee, number, None, param_type, original, context, values,
            )?;
            // PHP omits the parameter name from a variadic argument TypeError: the slot has
            // no single declared `$name`, so the message names only the argument position.
            eval_method_parameter_value_or_throw(
                callee, number, None, param_type, original, context, values,
            )?
        } else { original };
        let inserted = (|| {
            let key = match arg.name {
                Some(name) => values.string(&name)?,
                None => values.int(i64::try_from(number.checked_sub(index + 1)
                    .ok_or(EvalStatus::RuntimeFatal)?).map_err(|_| EvalStatus::RuntimeFatal)?)?,
            };
            bind_dynamic_variadic_arg(bound_args, variadic_index, key, value, arg.ref_target, values)
        })();
        let released = if value != original { release_expr_result(value, context, values) } else { Ok(()) };
        inserted.and(released)?;
    }
    Ok(())
}

/// Returns the matching non-variadic parameter index for one PHP named argument.
fn regular_method_param_index(
    params: &[String],
    variadic_index: Option<usize>,
    name: &str,
) -> Option<usize> {
    params
        .iter()
        .enumerate()
        .position(|(index, param)| Some(index) != variadic_index && param == name)
}

/// Appends one value into the method variadic array.
fn bind_dynamic_variadic_arg(
    bound_args: &mut [Option<BoundMethodArg>],
    variadic_index: Option<usize>,
    key: RuntimeCellHandle,
    value: RuntimeCellHandle,
    ref_target: Option<EvalReferenceTarget>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let index = variadic_index.ok_or(EvalStatus::RuntimeFatal)?;
    let bound = bound_args[index].as_mut().ok_or(EvalStatus::RuntimeFatal)?;
    let inserted = values.array_set(bound.value, key, value);
    if ref_target.is_none() || inserted.is_err() { values.release(key)?; }
    bound.value = inserted?;
    if let Some(ref_target) = ref_target {
        bound.variadic_ref_targets.push((key, ref_target));
    }
    Ok(())
}

/// Applies one eval method parameter type to a bound runtime value.
pub(in crate::interpreter) fn eval_method_parameter_value(
    param_type: &EvalParameterType,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_method_parameter_value_with_error(
        param_type, value, None, context, values,
    )
}

/// Applies one eval parameter type and reports a strict rejection as PHP's `TypeError`.
///
/// `callee`, `number`, and `parameter` describe the source call so PHP code can catch the
/// thrown `TypeError` with the same message php-src builds at a call boundary.
pub(in crate::interpreter) fn eval_method_parameter_value_or_throw(
    callee: &str,
    number: usize,
    parameter: Option<&str>,
    param_type: &EvalParameterType,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_method_parameter_value_with_error(
        param_type,
        value,
        Some((callee, number, parameter)),
        context,
        values,
    )
}

/// Applies one eval method parameter type, optionally raising a PHP argument `TypeError`.
fn eval_method_parameter_value_with_error(
    param_type: &EvalParameterType,
    value: RuntimeCellHandle,
    error: Option<(&str, usize, Option<&str>)>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if eval_method_parameter_type_accepts_exact(param_type, value, context, values)? {
        return Ok(value);
    }
    if param_type.is_intersection() {
        if context.current_function().is_some_and(|name| name.contains('<')) {
            return eval_throw_type_error("Value does not satisfy the specialized intersection type", context, values);
        }
        return Err(EvalStatus::RuntimeFatal);
    }
    if context.strict_types() {
        // PHP's strict mode accepts only exact types plus the int-to-float widening. Every
        // other scalar conversion (`"42"` to `int`, `true` to `int`, ...) is a type error.
        if values.type_tag(value)? == EVAL_TAG_INT
            && param_type
                .variants()
                .iter()
                .any(|variant| matches!(variant, EvalParameterTypeVariant::Float))
        {
            return values.cast_float(value);
        }
        if let Some((callee, number, parameter)) = error {
            return eval_throw_argument_type_error(
                callee,
                number,
                parameter,
                param_type,
                value,
                context,
                values,
            );
        }
    } else {
        for variant in param_type.variants() {
            if let Some(coerced) =
                eval_method_parameter_scalar_coercion(variant, value, context, values)?
            {
                return Ok(coerced);
            }
        }
    }
    if param_type.variants().iter().any(|ty| matches!(ty, EvalParameterTypeVariant::Generic(_)))
        || context.current_function().is_some_and(|name| name.contains('<')) {
        return eval_throw_type_error(&format!("Value does not satisfy {}", crate::eval_ir::generic_type(param_type)), context, values);
    }
    Err(EvalStatus::RuntimeFatal)
}

/// Applies a declared parameter type to one bound argument, naming it the way PHP does on failure.
///
/// `php -n` 8.5.6 says
/// `takesInt(): Argument #1 ($n) must be of type int, string given`, and appends
/// `, called in FILE on line N` when there is a call site to name. It is a catchable `TypeError`
/// rather than a fatal, which is what lets `try { … } catch (\TypeError)` around a strict call
/// work at all.
fn eval_method_parameter_bound_value(
    param_type: &EvalParameterType,
    value: RuntimeCellHandle,
    position: usize,
    param_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match eval_method_parameter_value(param_type, value, context, values) {
        Ok(value) => Ok(value),
        Err(EvalStatus::RuntimeFatal) => {
            let (file, _, line, _) = context.call_site();
            let call_site = if file.is_empty() {
                String::new()
            } else {
                format!(", called in {file} on line {line}")
            };
            let message = format!(
                "{}(): Argument #{} (${}) must be of type {}, {} given{}",
                context.current_function().unwrap_or_default(),
                position + 1,
                param_name,
                eval_declared_type_spelling(param_type),
                eval_given_type_spelling(value, values)?,
                call_site,
            );
            eval_throw_type_error(&message, context, values)
        }
        Err(status) => Err(status),
    }
}

/// Returns whether a value satisfies one eval parameter type without scalar coercion.
pub(in crate::interpreter) fn eval_method_parameter_type_accepts_exact(
    param_type: &EvalParameterType,
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let tag = values.type_tag(value)?;
    if tag == EVAL_TAG_NULL && param_type.allows_null() {
        return Ok(true);
    }
    if param_type.is_intersection() {
        for variant in param_type.variants() {
            if !eval_method_parameter_variant_accepts_exact(variant, value, tag, context, values)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    for variant in param_type.variants() {
        if eval_method_parameter_variant_accepts_exact(variant, value, tag, context, values)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Returns whether a value exactly satisfies one non-null eval parameter type atom.
fn eval_method_parameter_variant_accepts_exact(
    variant: &EvalParameterTypeVariant,
    value: RuntimeCellHandle,
    tag: u64,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    match variant {
        EvalParameterTypeVariant::Generic(ty) => generic_value_accepts(ty, value, context, values),
        EvalParameterTypeVariant::Array => Ok(matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC)),
        EvalParameterTypeVariant::Bool => Ok(tag == EVAL_TAG_BOOL),
        // `EVAL_TAG_CALLABLE` belongs here for the same reason the `Class("Closure")` arm below
        // already accepts it: a closure built by COMPILED code crosses as a descriptor cell, and
        // it is a callable in every sense PHP cares about. Leaving it out refused
        // `HtmlErrorRenderer::__construct(bool|callable $debug, ...)` the closure Symfony's own
        // container hands it, which is how a compiled prod container failed to build its error
        // renderer.
        EvalParameterTypeVariant::Callable => Ok(matches!(
            tag,
            EVAL_TAG_STRING | EVAL_TAG_ARRAY | EVAL_TAG_ASSOC | EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE
        )),
        EvalParameterTypeVariant::Class(class_name) => {
            eval_method_parameter_class_accepts(value, tag, class_name, context, values)
        }
        // PHP 8.2 value types accept ONE boolean each, not either.
        EvalParameterTypeVariant::False => Ok(tag == EVAL_TAG_BOOL && !values.truthy(value)?),
        EvalParameterTypeVariant::True => Ok(tag == EVAL_TAG_BOOL && values.truthy(value)?),
        EvalParameterTypeVariant::Float => Ok(tag == EVAL_TAG_FLOAT),
        EvalParameterTypeVariant::Int => Ok(tag == EVAL_TAG_INT),
        EvalParameterTypeVariant::Iterable => {
            if matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
                return Ok(true);
            }
            if eval_method_parameter_class_accepts(value, tag, "Traversable", context, values)? {
                return Ok(true);
            }
            eval_method_parameter_class_accepts(value, tag, "Iterator", context, values)
        }
        EvalParameterTypeVariant::Mixed => Ok(true),
        EvalParameterTypeVariant::Never | EvalParameterTypeVariant::Void => Ok(false),
        EvalParameterTypeVariant::Object => Ok(matches!(tag, EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE)),
        EvalParameterTypeVariant::String => Ok(tag == EVAL_TAG_STRING),
    }
}

/// Returns whether an object or native closure satisfies one class/interface parameter target.
fn eval_method_parameter_class_accepts(
    value: RuntimeCellHandle,
    tag: u64,
    class_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if let Some(template) = context.generic_template(class_name).filter(|template| !matches!(template.prototype.as_ref(), EvalStmt::FunctionDecl { .. })) {
        return generic_value_accepts(&erased_generic_type(template), value, context, values);
    }
    let target = eval_method_parameter_runtime_class_name(class_name, context)?;
    if tag == EVAL_TAG_CALLABLE {
        return Ok(target.eq_ignore_ascii_case("Closure"));
    }
    if tag != EVAL_TAG_OBJECT {
        return Ok(false);
    }
    if let Some(accepted) = dynamic_object_is_a(value, &target, false, context, values)? {
        return Ok(accepted);
    }
    values.object_is_a(value, &target, false)
}

/// Resolves late-bound class keywords inside eval method parameter type checks.
pub(in crate::interpreter) fn eval_method_parameter_runtime_class_name(
    class_name: &str,
    context: &ElephcEvalContext,
) -> Result<String, EvalStatus> {
    match class_name.to_ascii_lowercase().as_str() {
        "self" | "static" => context
            .current_class_scope()
            .map(str::to_string)
            .ok_or(EvalStatus::RuntimeFatal),
        "parent" => {
            let current = context
                .current_class_scope()
                .ok_or(EvalStatus::RuntimeFatal)?;
            context
                .class(current)
                .and_then(EvalClass::parent)
                .map(str::to_string)
                .ok_or(EvalStatus::RuntimeFatal)
        }
        _ => Ok(context
            .resolve_class_name(class_name)
            .unwrap_or_else(|| class_name.trim_start_matches('\\').to_string())),
    }
}

/// Applies PHP weak-mode scalar coercion for supported scalar parameter types.
pub(in crate::interpreter) fn eval_method_parameter_scalar_coercion(
    variant: &EvalParameterTypeVariant,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let tag = values.type_tag(value)?;
    match variant {
        EvalParameterTypeVariant::Bool if eval_method_scalar_coercible_tag(tag) => {
            values.cast_bool(value).map(Some)
        }
        EvalParameterTypeVariant::Float
            if eval_method_numeric_coercible_value(value, tag, values)? =>
        {
            values.cast_float(value).map(Some)
        }
        EvalParameterTypeVariant::Int
            if eval_method_numeric_coercible_value(value, tag, values)? =>
        {
            values.cast_int(value).map(Some)
        }
        EvalParameterTypeVariant::String if eval_method_scalar_coercible_tag(tag) => {
            values.cast_string(value).map(Some)
        }
        EvalParameterTypeVariant::String if tag == EVAL_TAG_OBJECT => {
            // A typed `string` parameter REJECTS an object without `__toString()` (the caller
            // then raises php's `TypeError`, `must be of type string, stdClass given`); only a
            // string CONTEXT throws `could not be converted to string`. Converting first made
            // `curl_escape($ch, new stdClass())` in eval, which reaches the compiled curl
            // function through this binder, die with the wrong, uncatchable-as-TypeError Error.
            if !eval_object_has_to_string(value, context, values)? {
                return Ok(None);
            }
            let coerced = eval_dynamic_object_string_context_value(value, context, values)?;
            if values.type_tag(coerced)? == EVAL_TAG_STRING {
                Ok(Some(coerced))
            } else {
                Ok(None)
            }
        }
        _ => Ok(None),
    }
}

/// Returns whether an OBJECT cell can be converted to a string, i.e. whether it has a usable
/// `__toString()`.
///
/// The question a TYPED `string` PARAMETER asks, which is not the one
/// [`eval_string_context_value`] answers. A string context that cannot convert throws
/// `Object of class X could not be converted to string`; a typed parameter that cannot accept
/// the value throws `f(): Argument #N ($p) must be of type string, X given` INSTEAD, and the
/// caller has to know which before attempting the conversion. php-src draws the same line:
/// `curl_escape($ch, new stdClass())` is a `TypeError`, while `(string) new stdClass()` is an
/// `Error`.
///
/// Mirrors the two dispatch branches below exactly — an eval-declared class is asked for a
/// public, non-static, non-abstract, zero-parameter `__toString`, and a runtime object is asked
/// for eval's own synthetic implementations plus the AOT dispatch metadata — so a value this
/// reports `true` for is one those branches will convert.
///
/// Non-object cells answer `false`: they never take the `__toString` path at all, and a caller
/// deciding whether to reject them is asking a different question (`null`, `int`, `float` and
/// `bool` all coerce to `string` under PHP's coercive typing).
///
/// Shared by ordinary builtin string-union binding and optional curl argument validation, used
/// by `eval_method_parameter_scalar_coercion` for every typed `string` parameter, and by
/// `builtins::curl::handle::eval_curl_string_argument`.
pub(in crate::interpreter) fn eval_object_has_to_string(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if values.type_tag(value)? != EVAL_TAG_OBJECT {
        return Ok(false);
    }
    let identity = values.object_identity(value)?;
    if let Some(class) = context.dynamic_object_class(identity) {
        let called_class_name = class.name().to_string();
        let Some((_, method)) = context.class_method(&called_class_name, "__toString") else {
            return match context.class_native_parent_name(&called_class_name) {
                Some(parent) => eval_native_class_has_tostring(&parent, context, values),
                None => Ok(false),
            };
        };
        return Ok(method.visibility() == EvalVisibility::Public
            && !method.is_static()
            && !method.is_abstract()
            && method.params().is_empty());
    }
    let class_name = runtime_object_class_name(value, values)?;
    if eval_runtime_object_has_interpreter_tostring(identity, &class_name, context) {
        return Ok(true);
    }
    eval_native_class_has_tostring(&class_name, context, values)
}

/// Converts objects in string contexts through the applicable `__toString()` dispatch path.
pub(in crate::interpreter) fn eval_string_context_value(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if values.type_tag(value)? != EVAL_TAG_OBJECT {
        return Ok(value);
    }
    eval_dynamic_object_string_context_value(value, context, values)
}

/// Applies an internal class scalar-cast adapter when the object's native hierarchy declares
/// one (`__elephc_to_int`, `__elephc_to_float`, `__elephc_to_bool`).
///
/// Returns `None` for non-objects and ordinary objects, so callers keep PHP's generic scalar
/// cast semantics. The adapter is what makes `(int) new GMP("42")` and `intval($gmp)` agree
/// with compiled code instead of treating the object as `1`/`0`.
pub(in crate::interpreter) fn eval_object_scalar_adapter(
    value: RuntimeCellHandle,
    adapter: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if values.type_tag(value)? != EVAL_TAG_OBJECT {
        return Ok(None);
    }
    let class_name = runtime_object_class_name(value, values)?;
    if context
        .native_method_signature(&class_name, adapter)
        .is_none()
        && eval_aot_method_dispatch_metadata_in_hierarchy(&class_name, adapter, context, values)?
            .is_none()
    {
        return Ok(None);
    }
    eval_method_call_result(value, adapter, Vec::new(), context, values).map(Some)
}

/// Invokes `__toString()` for eval-declared objects or throws PHP's missing-hook error.
fn eval_dynamic_object_string_context_value(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let identity = values.object_identity(value)?;
    let Some(class) = context.dynamic_object_class(identity) else {
        return eval_runtime_object_string_context_value(value, context, values);
    };
    let called_class_name = class.name().to_string();
    let Some((declaring_class, method)) = context.class_method(&called_class_name, "__toString")
    else {
        if let Some(parent) = context.class_native_parent_name(&called_class_name) {
            if eval_native_class_has_tostring(&parent, context, values)? {
                let result = eval_method_call_result_with_evaluated_args(
                    value, "__toString", Vec::new(), context, values,
                )?;
                return eval_tostring_result_to_string(result, values);
            }
        }
        return eval_throw_object_to_string_error(&called_class_name, context, values);
    };
    if method.visibility() != EvalVisibility::Public
        || method.is_static()
        || method.is_abstract()
        || !method.params().is_empty()
    {
        return Err(EvalStatus::RuntimeFatal);
    }
    let result = eval_dynamic_method_with_values(
        &declaring_class,
        &called_class_name,
        &method,
        value,
        Vec::new(),
        context,
        values,
    )?;
    eval_tostring_result_to_string(result, values)
}

/// Invokes the interpreter method dispatcher for AOT/native objects in string contexts.
fn eval_runtime_object_string_context_value(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let identity = values.object_identity(value)?;
    let class_name = runtime_object_class_name(value, values)?;
    if !eval_runtime_object_has_interpreter_tostring(identity, &class_name, context)
        && !eval_native_class_has_tostring(&class_name, context, values)?
    {
        return eval_throw_object_to_string_error(&class_name, context, values);
    }
    let result = eval_method_call_result_with_evaluated_args(
        value,
        "__toString",
        Vec::new(),
        context,
        values,
    )?;
    eval_tostring_result_to_string(result, values)
}

/// Checks the native hierarchy shared by runtime objects and eval-declared subclasses.
fn eval_native_class_has_tostring(
    class_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if context.native_method_signature(class_name, "__toString").is_some() {
        return Ok(true);
    }
    Ok(eval_aot_method_dispatch_metadata_in_hierarchy(
        class_name, "__toString", context, values,
    )?.is_some())
}

/// Returns whether eval owns a synthetic `__toString()` implementation for the runtime object.
fn eval_runtime_object_has_interpreter_tostring(
    identity: u64,
    class_name: &str,
    context: &ElephcEvalContext,
) -> bool {
    context.eval_reflection_class_name(identity).is_some()
        || context.eval_reflection_function_name(identity).is_some()
        || context.eval_reflection_method(identity).is_some()
        || context.eval_reflection_property(identity).is_some()
        || context.eval_reflection_class_constant(identity).is_some()
        || eval_runtime_class_name_has_reflection_tostring(class_name)
}

/// Returns whether a synthetic reflection class has `__toString()` handled by eval dispatch.
fn eval_runtime_class_name_has_reflection_tostring(class_name: &str) -> bool {
    let class_name = class_name.trim_start_matches('\\');
    [
        "ReflectionParameter",
        "ReflectionNamedType",
        "ReflectionUnionType",
        "ReflectionIntersectionType",
    ]
    .iter()
    .any(|reflection_class| class_name.eq_ignore_ascii_case(reflection_class))
}

/// Throws PHP's catchable object-to-string conversion error.
fn eval_throw_object_to_string_error<T>(
    class_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_error(
        &format!(
            "Object of class {} could not be converted to string",
            class_name.trim_start_matches('\\')
        ),
        context,
        values,
    )
}

/// Normalizes one `__toString()` result to a boxed string cell.
fn eval_tostring_result_to_string(
    result: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if values.type_tag(result)? == EVAL_TAG_STRING {
        return Ok(result);
    }
    let coerced = values.cast_string(result)?;
    values.release(result)?;
    Ok(coerced)
}

/// Returns whether a runtime tag can be weakly coerced to string/bool parameters.
fn eval_method_scalar_coercible_tag(tag: u64) -> bool {
    matches!(
        tag,
        EVAL_TAG_INT | EVAL_TAG_FLOAT | EVAL_TAG_STRING | EVAL_TAG_BOOL
    )
}

/// Returns whether a runtime value can be weakly coerced to a numeric parameter.
fn eval_method_numeric_coercible_value(
    value: RuntimeCellHandle,
    tag: u64,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    match tag {
        EVAL_TAG_INT | EVAL_TAG_FLOAT | EVAL_TAG_BOOL => Ok(true),
        EVAL_TAG_STRING => Ok(eval_is_numeric_string(&values.string_bytes(value)?)),
        _ => Ok(false),
    }
}

/// Evaluates a parameter default outside a call binding (reflection, `get_class_vars()`),
/// raising its deprecation notices on every evaluation.
pub(in crate::interpreter) fn eval_method_parameter_default(
    default: &EvalExpr,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !eval_method_default_expr_is_supported(default) {
        return Err(EvalStatus::UnsupportedConstruct);
    }
    let mut default_scope = ElephcEvalScope::new();
    context.enter_constant_expression();
    let value = eval_owned_expr(default, context, &mut default_scope, values);
    context.leave_constant_expression();
    value
}

/// Evaluates the default of parameter `site` (`callable#position`) for a call that omitted
/// it. php-src evaluates a default, raising its deprecation notices at the reads, until a
/// successful evaluation yields a value that is not refcounted; it caches that value and the
/// site never reports again. A default that throws, or whose value is refcounted, is evaluated
/// (and reports) again on the next call. The site names the declaration, since a callable is
/// copied for each call.
pub(in crate::interpreter) fn eval_method_parameter_default_at(
    default: &EvalExpr,
    site: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !eval_method_default_expr_is_supported(default) {
        return Err(EvalStatus::UnsupportedConstruct);
    }
    let cached = context.default_site_reported(site);
    let mut default_scope = ElephcEvalScope::new();
    if cached {
        context.begin_deprecation_silence();
    }
    context.enter_constant_expression();
    let value = eval_owned_expr(default, context, &mut default_scope, values);
    context.leave_constant_expression();
    if cached {
        context.end_deprecation_silence();
    }
    let value = value?;
    if !cached
        && !context.deprecations_silenced()
        && !super::super::statements::eval_parameter_default_is_refcounted(default, value, context, values)?
    {
        context.first_default_site_report(site);
    }
    Ok(value)
}

/// Returns whether an EvalIR expression can be safely evaluated as a method default.
fn eval_method_default_expr_is_supported(expr: &EvalExpr) -> bool {
    match expr {
        EvalExpr::ArrayGet { array, index } => {
            eval_method_default_expr_is_supported(array) && eval_method_default_expr_is_supported(index)
        }
        EvalExpr::Array(elements) => elements
            .iter()
            .all(eval_method_default_array_element_is_supported),
        EvalExpr::Const(_) | EvalExpr::Magic(_) => true,
        EvalExpr::ConstFetch(_) | EvalExpr::NamespacedConstFetch { .. } => true,
        EvalExpr::ClassConstantFetch { class_name, .. }
        | EvalExpr::ClassNameFetch { class_name } => {
            eval_method_default_class_receiver_is_supported(class_name)
        }
        EvalExpr::NewObject { class_name, args } => {
            eval_method_default_class_receiver_is_supported(class_name)
                && args.iter().all(eval_method_default_call_arg_is_supported)
        }
        EvalExpr::NewAnonymousClass { .. } => false,
        EvalExpr::NullCoalesce { value, default } => {
            eval_method_default_expr_is_supported(value)
                && eval_method_default_expr_is_supported(default)
        }
        EvalExpr::Ternary {
            condition,
            then_branch,
            else_branch,
        } => {
            eval_method_default_expr_is_supported(condition)
                && then_branch
                    .as_deref()
                    .is_none_or(eval_method_default_expr_is_supported)
                && eval_method_default_expr_is_supported(else_branch)
        }
        EvalExpr::Cast { expr, .. } => eval_method_default_expr_is_supported(expr),
        EvalExpr::Unary { expr, .. } => eval_method_default_expr_is_supported(expr),
        EvalExpr::Binary { left, right, .. } => {
            eval_method_default_expr_is_supported(left)
                && eval_method_default_expr_is_supported(right)
        }
        _ => false,
    }
}

/// Returns whether one object-construction argument is safe inside a method default.
fn eval_method_default_call_arg_is_supported(arg: &EvalCallArg) -> bool {
    !arg.is_spread() && eval_method_default_expr_is_supported(arg.value())
}

/// Returns whether one array default element contains only supported constant expressions.
fn eval_method_default_array_element_is_supported(element: &EvalArrayElement) -> bool {
    match element {
        EvalArrayElement::Value(value) => eval_method_default_expr_is_supported(value),
        // A spread has to READ its operand, so it is never a compile-time constant default.
        EvalArrayElement::Reference(_) | EvalArrayElement::Spread(_) => false,
        EvalArrayElement::KeyValue { key, value } => {
            eval_method_default_expr_is_supported(key)
                && eval_method_default_expr_is_supported(value)
        }
        EvalArrayElement::KeyReference { .. } => false,
    }
}

/// Returns whether a class-like receiver is legal in a compile-time method default.
fn eval_method_default_class_receiver_is_supported(class_name: &str) -> bool {
    !class_name
        .trim_start_matches('\\')
        .eq_ignore_ascii_case("static")
}

/// Binds one positional dynamic-call value to the next declared parameter slot.
pub(in crate::interpreter) fn bind_dynamic_positional_arg(
    bound_args: &mut [Option<RuntimeCellHandle>],
    next_positional: &mut usize,
    value: RuntimeCellHandle,
) -> Result<(), EvalStatus> {
    if *next_positional >= bound_args.len() || bound_args[*next_positional].is_some() {
        return Err(EvalStatus::RuntimeFatal);
    }
    bound_args[*next_positional] = Some(value);
    *next_positional += 1;
    Ok(())
}

/// Binds one named dynamic-call value to the matching declared parameter slot.
pub(in crate::interpreter) fn bind_dynamic_named_arg(
    params: &[String],
    bound_args: &mut [Option<RuntimeCellHandle>],
    name: &str,
    value: RuntimeCellHandle,
) -> Result<(), EvalStatus> {
    let Some(param_index) = params.iter().position(|param| param == name) else {
        return Err(EvalStatus::RuntimeFatal);
    };
    if bound_args[param_index].is_some() {
        return Err(EvalStatus::RuntimeFatal);
    }
    bound_args[param_index] = Some(value);
    Ok(())
}
