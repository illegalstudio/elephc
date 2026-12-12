//! Purpose:
//! Declarative eval registry entry for `implode`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Direct and evaluated-argument dispatch stay in this leaf.
//! - Both overloads report PHP's catchable argument TypeErrors.

eval_builtin! {
    contract: "implode",
    area: String,
    source_arguments: true,
    direct: StringSplitJoin,
    values: StringSplitJoin,
}

use super::super::super::*;

/// PHP's overload error when the optional array was not supplied or is null, completed by the
/// called name (`implode` or `join`).
const IMPLODE_NULL_TYPE_ERROR: &str = "If argument #1 ($separator) is of type string, \
argument #2 ($array) must be of type array, null given";

/// Evaluates PHP `implode()` over separator and array expressions.
pub(in crate::interpreter) fn eval_builtin_implode(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let operands = match args {
        [array] => vec![array],
        [separator, array] => vec![separator, array],
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    with_eval_operands(&operands, context, scope, values, |args, context, _, values| {
        // Zend specializes a direct one-argument implode call as an array-only join. It
        // reports this overload error without attempting separator coercion.
        if let [array] = args {
            if !matches!(values.type_tag(*array)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
                return eval_throw_type_error(
                    &format!("implode(): {IMPLODE_NULL_TYPE_ERROR}"),
                    context,
                    values,
                );
            }
        }
        // The two-argument form runs PHP's three measured checks in order: the separator
        // must have a string form, then the array/`?array` table check, then the null
        // overload sentence naming both parameters.
        if let [separator, array] = args {
            super::super::array::array_arg_check::eval_expect_implode_args(
                *separator, *array, context, values,
            )?;
        }
        eval_implode_named_result("implode", args, context, values)
    })
}

/// Joins array values in eval iteration order using PHP string conversion.
///
/// `name` is the called PHP function (`implode` or its `join` alias) the diagnostics report.
pub(in crate::interpreter) fn eval_implode_result(
    name: &str,
    separator: Option<RuntimeCellHandle>,
    array: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(array)?;
    if !matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        let first_argument = separator.is_none()
            && (matches!(tag, EVAL_TAG_RESOURCE | EVAL_TAG_CALLABLE)
                || (tag == EVAL_TAG_OBJECT
                    && !eval_object_has_to_string(array, context, values)?));
        if separator.is_none() && tag == EVAL_TAG_OBJECT && !first_argument {
            let rendered = eval_string_context_value(array.borrowed(), context, values)?;
            with_eval_value_lease(rendered, context, values, |_, _, _| Ok(()))?;
        }
        let message = if first_argument {
            let given = eval_given_type_name(array, context, values)?;
            format!("{name}(): Argument #1 ($separator) must be of type array|string, {given} given")
        } else if separator.is_none() || tag == EVAL_TAG_NULL {
            format!("{name}(): {IMPLODE_NULL_TYPE_ERROR}")
        } else {
            let given = eval_given_type_name(array, context, values)?;
            format!("{name}(): Argument #2 ($array) must be of type ?array, {given} given")
        };
        return eval_throw_type_error(&message, context, values);
    }
    // Objects go through the eval string context so eval-declared `__toString()` methods run
    // (with their side effects and exceptions) instead of reading the native backing object.
    // PHP converts the separator before any element.
    let separator = match separator {
        Some(separator) => {
            let rendered = eval_string_context_value(separator.borrowed(), context, values)?;
            let mut bytes = Vec::new();
            with_eval_value_lease(rendered, context, values, |rendered, _, values| {
                bytes = values.string_bytes(rendered)?;
                Ok(())
            })?;
            bytes
        }
        None => Vec::new(),
    };
    let len = values.array_len(array)?;
    let mut output = Vec::new();
    for position in 0..len {
        if position > 0 {
            output.extend_from_slice(&separator);
        }
        let key = values.array_iter_key(array, position)?;
        with_eval_value_lease(key, context, values, |key, context, values| {
            let value = values.array_get(array, key)?;
            with_eval_value_lease(value, context, values, |value, context, values| {
                let rendered = eval_string_context_value(value.borrowed(), context, values)?;
                with_eval_value_lease(rendered, context, values, |rendered, _, values| {
                    output.extend_from_slice(&values.string_bytes(rendered)?);
                    Ok(())
                })
            })
        })?;
    }
    values.string_bytes_value(&output)
}

/// Dispatches evaluated `implode()` calls through the builtin leaf.
///
/// The evaluated-argument road needs the eval context for the same reason the direct one
/// does: a badly typed argument leaves through a catchable `TypeError`, not a fatal.
pub(in crate::interpreter) fn eval_implode_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if let [separator, array] = evaluated_args {
        super::super::array::array_arg_check::eval_expect_implode_args(
            *separator, *array, context, values,
        )?;
    }
    eval_implode_named_result("implode", evaluated_args, context, values)
}

/// Binds evaluated `implode()`/`join()` operands by count and joins them under `name`.
pub(in crate::interpreter) fn eval_implode_named_result(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [array] => eval_implode_result(name, None, *array, context, values),
        [separator, array] => {
            eval_implode_result(name, Some(*separator), *array, context, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}
