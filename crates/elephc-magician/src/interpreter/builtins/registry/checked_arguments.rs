//! Purpose:
//! Refuses and converts the evaluated arguments of builtins that bind their own parameters,
//! because they keep a by-reference target or need the caller's scope.
//!
//! Called from:
//! - Direct calls of the intercepted builtins (`preg_match()`, `flock()`, `stream_select()`, ...).
//! - `dynamic_mutation`, for the same builtins reached through a callable.
//! - `array::mutation`, for the array mutators.
//!
//! Key details:
//! - The naming errors come first, then the count, then the types, as PHP orders them.
//! - A converted value is owned here and stays alive until the builtin returned.

use super::super::super::*;
use super::super::*;
use super::super::spec::EvalBuiltinSpec;

/// Runs an intercepted builtin over evaluated arguments PHP accepts for it.
pub(in crate::interpreter) fn with_eval_builtin_call_arguments<V: RuntimeValueOps>(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    consume: impl FnOnce(
        Vec<EvaluatedCallArg>, &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V,
    ) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_call_arguments(args, context, scope, values, |mut arguments, context, scope, values| {
        let owned = eval_check_builtin_call_arguments(name, &mut arguments, Some(scope), context, values)?;
        let result = consume(arguments, context, scope, values);
        finish_eval_argument_values(result, owned, context, values)
    })
}

/// Checks evaluated arguments in place and returns the owners of the converted ones.
pub(in crate::interpreter) fn eval_check_builtin_call_arguments(
    name: &str,
    arguments: &mut [EvaluatedCallArg],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    let Some(spec) = eval_declared_builtin_spec(name) else { return Ok(Vec::new()) };
    let slots = eval_builtin_argument_slots(spec, arguments.iter().map(|argument| argument.name.as_deref()), context, values)?;
    let mut owned = Vec::new();
    // PHP checks and converts in parameter order, whatever order the arguments were written in.
    for index in eval_parameter_order(&slots) {
        let (argument, slot) = (&mut arguments[index], slots[index]);
        match eval_check_builtin_argument(spec, slot, argument.value, lexical_scope, context, values) {
            Ok(None) => {}
            Ok(Some(converted)) => {
                argument.value = converted.borrowed();
                owned.push(converted);
            }
            Err(status) => {
                for value in owned {
                    let _ = eval_release_value(context, values, value);
                }
                return Err(status);
            }
        }
    }
    Ok(owned)
}

/// Returns the argument positions sorted by the parameter slot each one fills.
pub(in crate::interpreter) fn eval_parameter_order(slots: &[usize]) -> Vec<usize> {
    let mut order = (0..slots.len()).collect::<Vec<_>>();
    order.sort_by_key(|&index| slots[index]);
    order
}

/// Returns the parameter slot of each argument, or throws PHP's naming and count errors.
pub(in crate::interpreter) fn eval_builtin_argument_slots<'a>(
    spec: &EvalBuiltinSpec,
    names: impl Iterator<Item = Option<&'a str>>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<usize>, EvalStatus> {
    let names = names.collect::<Vec<_>>();
    if names.iter().all(Option::is_none) {
        eval_check_builtin_arity(spec.name, names.len(), context, values)?;
        return Ok((0..names.len()).collect());
    }
    let parameters = eval_builtin_param_names(spec.name).ok_or(EvalStatus::RuntimeFatal)?;
    let arity = spec.php_arity();
    let nameable = if arity.max.is_none() { parameters.len().saturating_sub(1) } else { parameters.len() };
    let mut slots = Vec::with_capacity(names.len());
    for (position, name) in names.iter().enumerate() {
        let Some(name) = name else {
            slots.push(position);
            continue;
        };
        match parameters[..nameable].iter().position(|parameter| parameter == name) {
            Some(slot) if slots.contains(&slot) => {
                return eval_throw_overwritten_argument(name, context, values);
            }
            Some(slot) => slots.push(slot),
            None if arity.max.is_none() => {
                let message = format!("{}() does not accept unknown named parameters", spec.name);
                return eval_throw_argument_count_error(&message, context, values);
            }
            None => return eval_throw_unknown_named_argument(name, context, values),
        }
    }
    let last = slots.iter().copied().max().unwrap_or(0);
    let holes = (0..nameable).filter(|slot| !slots.contains(slot));
    for hole in holes {
        let reason = if hole < arity.min {
            "not passed"
        } else if hole < last
            && matches!(eval_builtin_default_value(spec.name, hole), None | Some(EvalBuiltinDefaultValue::Unknown))
        {
            "must be passed explicitly, because the default value is not known"
        } else {
            continue;
        };
        let message = format!("{}(): Argument #{} (${}) {reason}", spec.name, hole + 1, parameters[hole]);
        return eval_throw_argument_count_error(&message, context, values);
    }
    Ok(slots)
}

/// Refuses named arguments a builtin does not declare before they are bound to its parameters.
pub(in crate::interpreter) fn eval_check_builtin_argument_names(
    name: &str,
    arguments: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if arguments.iter().all(|argument| argument.name.is_none()) {
        return Ok(());
    }
    let Some(spec) = eval_declared_builtin_spec(name) else { return Ok(()) };
    eval_builtin_argument_slots(spec, arguments.iter().map(|argument| argument.name.as_deref()), context, values)
        .map(drop)
}
