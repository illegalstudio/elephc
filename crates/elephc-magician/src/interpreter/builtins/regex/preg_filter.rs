//! Purpose:
//! Eval registry entry and implementation for `preg_filter`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Like `preg_replace()`, but non-matching subjects are dropped: a string
//!   subject with no match returns null, an array subject keeps only the
//!   entries that matched (keys preserved).

use super::super::super::*;
use super::*;

eval_builtin! {
    contract: "preg_filter",
    area: Regex,
    direct: PregFilter,
    values: PregFilter,
}

/// Evaluates PHP `preg_filter()` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_preg_filter(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let evaluated = args
        .iter()
        .map(|arg| eval_expr(arg, context, scope, values))
        .collect::<Result<Vec<_>, _>>()?;
    eval_preg_filter_values_result(&evaluated, context, values)
}

/// Dispatches by-value `preg_filter()` calls after argument binding.
pub(in crate::interpreter) fn eval_preg_filter_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (pattern, replacement, subject) = match evaluated_args {
        [pattern, replacement, subject, ..] => (*pattern, *replacement, *subject),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let regex = match eval_preg_callback_pattern(pattern, values)? {
        EvalPregCallbackPattern::Compiled(regex) => regex,
        EvalPregCallbackPattern::Invalid => return values.null(),
        EvalPregCallbackPattern::UnsupportedModifier => return Err(EvalStatus::RuntimeFatal),
    };
    let replacement = values.string_bytes(replacement)?;
    if values.type_tag(subject)? == EVAL_TAG_ARRAY || values.type_tag(subject)? == EVAL_TAG_ASSOC {
        let len = values.array_len(subject)?;
        let mut result = values.assoc_new(len)?;
        let result = &mut result;
        for position in 0..len {
            let key = values.array_iter_key(subject, position)?;
            with_eval_value_lease(key, context, values, |key, context, values| {
                let value = values.array_get(subject, key)?;
                with_eval_value_lease(value, context, values, |value, context, values| {
                    let bytes = eval_preg_subject_bytes(value, values)?;
                    if !regex.is_match(&bytes) || eval_preg_failed() {
                        return Ok(());
                    }
                    let replaced = eval_preg_replace_one(&regex, &replacement, &bytes, values)?;
                    *result = values.array_set(*result, key, replaced)?;
                    Ok(())
                })
            })?;
        }
        if eval_preg_failed() {
            return values.null();
        }
        Ok(*result)
    } else {
        let subject = eval_preg_subject_bytes(subject, values)?;
        if !regex.is_match(&subject) || eval_preg_failed() {
            return values.null();
        }
        eval_preg_replace_one(&regex, &replacement, &subject, values)
    }
}

/// Applies one regex with a backreference-expanded replacement to one subject.
fn eval_preg_replace_one(
    regex: &Regex,
    replacement: &[u8],
    subject: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut result = Vec::with_capacity(subject.len());
    let mut cursor = 0;
    for captures in regex.captures_iter(subject) {
        let Some(matched) = captures.get(0) else {
            continue;
        };
        result.extend_from_slice(&subject[cursor..matched.start()]);
        eval_preg_expand_replacement(replacement, subject, &captures, &mut result);
        cursor = matched.end();
    }
    if eval_preg_failed() {
        return values.null();
    }
    result.extend_from_slice(&subject[cursor..]);
    values.string_bytes_value(&result)
}
