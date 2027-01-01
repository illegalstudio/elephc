//! Purpose:
//! Shared argument binding for source-sensitive array mutator builtins.
//!
//! Called from:
//! - `crate::interpreter::builtins::array` mutating builtin owners.
//!
//! Key details:
//! - The helper keeps the by-reference storage target together with the current
//!   array cell so callers can write back replacements after PHP-visible work.
//! - Every argument is evaluated in source order before PHP checks any of them.

use super::super::super::*;
use super::super::*;

/// The arguments of one array mutator call, in parameter order.
pub(in crate::interpreter) struct EvalArrayMutatorArguments {
    pub(in crate::interpreter) array: RuntimeCellHandle,
    pub(in crate::interpreter) target: EvalReferenceTarget,
    /// The arguments after the array; the tail of a variadic mutator follows its first value.
    pub(in crate::interpreter) rest: Vec<Option<RuntimeCellHandle>>,
}

/// Binds an array mutator's arguments, runs `operate` on them and releases what evaluating
/// and converting the arguments allocated.
pub(in crate::interpreter) fn with_eval_array_mutator_arguments<V: RuntimeValueOps, T>(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    operate: impl FnOnce(
        EvalArrayMutatorArguments, &mut ElephcEvalContext, &mut ElephcEvalScope, &mut V,
    ) -> Result<T, EvalStatus>,
) -> Result<T, EvalStatus> {
    let mut owned = Vec::new();
    let result = eval_array_mutator_arguments(name, args, context, scope, values, &mut owned)
        .and_then(|arguments| operate(arguments, context, scope, values));
    let released = owned.into_iter().rev().fold(Ok(()), |released, value| {
        released.and(release_expr_result(value, context, values))
    });
    result.and_then(|result| released.map(|()| result))
}

/// Evaluates an array mutator's arguments and refuses the ones PHP refuses.
fn eval_array_mutator_arguments(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
    owned: &mut Vec<RuntimeCellHandle>,
) -> Result<EvalArrayMutatorArguments, EvalStatus> {
    let mut arguments = Vec::with_capacity(args.len());
    let mut saw_named = false;
    for arg in args {
        if arg.is_spread() {
            let operand = eval_located_arg(arg, context, scope, values)?;
            owned.push(operand);
            let unpacked = match eval_spread_traversable(operand, context, values)? {
                Some(elements) => {
                    owned.push(elements);
                    elements
                }
                None => operand,
            };
            let first = arguments.len();
            let appended = append_unpacked_call_arg_values(unpacked, &mut arguments, &mut saw_named, context, values);
            owned.extend(arguments[first..].iter().map(|argument| argument.value));
            appended?;
            continue;
        }
        saw_named |= arg.name().is_some();
        let receives_array = arg.name().map_or(arguments.is_empty(), |name| name == "array");
        let (value, ref_target) = if receives_array {
            let _site = argument_site(arg);
            eval_call_arg_value(arg.value(), context, scope, values)?
        } else {
            (eval_located_arg(arg, context, scope, values)?, None)
        };
        owned.push(value);
        arguments.push(EvaluatedCallArg {
            evaluation_owner: None,
            name: arg.name().map(str::to_string),
            value,
            ref_target,
        });
    }
    let spec = eval_declared_builtin_spec(name).ok_or(EvalStatus::RuntimeFatal)?;
    let slots = eval_builtin_argument_slots(
        spec, arguments.iter().map(|argument| argument.name.as_deref()), context, values,
    )?;
    let variadic = spec.php_arity().max.is_none();
    let declared = eval_builtin_param_names(name).map_or(0, <[_]>::len);
    if !variadic && slots.iter().any(|slot| *slot >= declared) {
        // PHP takes an argument (`sort()`'s `$flags`) that this mutator does not implement.
        return Err(EvalStatus::RuntimeFatal);
    }
    let mut bound = Vec::new();
    for index in eval_parameter_order(&slots) {
        let (argument, slot) = (&arguments[index], slots[index]);
        let converted = eval_check_builtin_argument(spec, slot, argument.value, Some(scope), context, values)?;
        owned.extend(converted);
        if bound.len() <= slot { bound.resize(slot + 1, None); }
        bound[slot] = Some(converted.unwrap_or(argument.value));
    }
    let array = slots.iter().position(|slot| *slot == 0).ok_or(EvalStatus::RuntimeFatal)?;
    let target = arguments[array].ref_target.clone().ok_or(EvalStatus::RuntimeFatal)?;
    let mut bound = bound.into_iter();
    let array = bound.next().flatten().ok_or(EvalStatus::RuntimeFatal)?;
    Ok(EvalArrayMutatorArguments { array, target, rest: bound.collect() })
}
