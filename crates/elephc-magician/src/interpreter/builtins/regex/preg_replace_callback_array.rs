//! Purpose:
//! Eval registry entry and implementation for `preg_replace_callback_array()`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Each entry of the `$pattern` map maps one pattern to its own callback;
//!   entries apply in map order, each over the previous entry's result.
//! - Subjects may be a single string or an array whose keys are preserved.
//! - An entry whose pattern fails to compile is omitted, like php-src.

use super::super::super::*;
use super::*;

eval_builtin! {
    contract: "preg_replace_callback_array",
    area: Regex,
    direct: PregReplaceCallbackArray,
    values: PregReplaceCallbackArray,
}

/// Evaluates PHP `preg_replace_callback_array()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_replace_callback_array(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let evaluated = args
        .iter()
        .map(|arg| eval_expr(arg, context, scope, values))
        .collect::<Result<Vec<_>, _>>()?;
    eval_preg_replace_callback_array_values_result(&evaluated, Some(scope), context, values)
}

/// Dispatches by-value `preg_replace_callback_array()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_replace_callback_array_values_result(
    evaluated_args: &[RuntimeCellHandle],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (pattern, subject) = match evaluated_args {
        [pattern, subject, ..] => (*pattern, *subject),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    if values.type_tag(subject)? != EVAL_TAG_ARRAY && values.type_tag(subject)? != EVAL_TAG_ASSOC {
        // String subject: apply each pattern/callback pair in order.
        let mut current = subject;
        let len = values.array_len(pattern).unwrap_or(0);
        for position in 0..len {
            let key = values.array_iter_key(pattern, position)?;
            with_eval_value_lease(key, context, values, |key, context, values| {
                if values.type_tag(key)? != EVAL_TAG_STRING {
                    return eval_throw_type_error(
                        "preg_replace_callback_array(): Argument #1 ($pattern) must contain only string patterns as keys",
                        context,
                        values,
                    );
                }
                let callback = values.array_get(pattern, key)?;
                with_eval_value_lease(callback, context, values, |callback, context, values| {
                    let next = eval_preg_replace_callback_values_result(
                        &[key, callback, current],
                        lexical_scope,
                        context,
                        values,
                    )?;
                    current = next;
                    Ok(())
                })
            })?;
        }
        return Ok(current);
    }
    // Array subject: each entry is replaced independently, keys preserved.
    let len = values.array_len(subject)?;
    let mut result = values.assoc_new(len)?;
    for position in 0..len {
        let key = values.array_iter_key(subject, position)?;
        with_eval_value_lease(key, context, values, |key, context, values| {
            let value = values.array_get(subject, key)?;
            with_eval_value_lease(value, context, values, |value, context, values| {
                let mut current = value;
                let plen = values.array_len(pattern).unwrap_or(0);
                for p in 0..plen {
                    let pkey = values.array_iter_key(pattern, p)?;
                    with_eval_value_lease(pkey, context, values, |pkey, context, values| {
                        if values.type_tag(pkey)? != EVAL_TAG_STRING {
                            return eval_throw_type_error(
                                "preg_replace_callback_array(): Argument #1 ($pattern) must contain only string patterns as keys",
                                context,
                                values,
                            );
                        }
                        let callback = values.array_get(pattern, pkey)?;
                        with_eval_value_lease(callback, context, values, |callback, context, values| {
                            let next = eval_preg_replace_callback_values_result(
                                &[pkey, callback, current],
                                lexical_scope,
                                context,
                                values,
                            )?;
                            current = next;
                            Ok(())
                        })
                    })?;
                }
                result = values.array_set(result, key, current)?;
                Ok(())
            })
        })?;
    }
    Ok(result)
}
