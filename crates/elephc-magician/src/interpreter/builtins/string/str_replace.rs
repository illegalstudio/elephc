//! Purpose:
//! Declarative eval registry entry for `str_replace`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the string-replace hook.

eval_builtin! {
    contract: "str_replace",
    area: String,
    direct: StrReplace,
    values: StrReplace,
}

use super::super::super::*;

/// Evaluates PHP's `str_replace(...)` or `str_ireplace(...)` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_str_replace(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [search, replace, subject] = args else {
        // The by-reference `$count` needs the caller's reference target.
        let args = args.iter().cloned().map(EvalCallArg::positional).collect::<Vec<_>>();
        return eval_bound_str_replace_call(name, &args, context, scope, values);
    };
    let search = eval_expr(search, context, scope, values)?;
    let replace = eval_expr(replace, context, scope, values)?;
    let subject = eval_expr(subject, context, scope, values)?;
    eval_str_replace_result(name, search, replace, subject, context, values)
}

/// Evaluates a replacement call with names, a spread or `$count`, binding `$count` by reference.
pub(in crate::interpreter) fn eval_bound_str_replace_call(
    name: &str,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let modes = CallArgumentModes::for_builtin(name);
    with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |evaluated, context, _, values| {
        if let Some(result) = eval_dynamic_str_replace_call(name, &evaluated, context, values)? {
            return Ok(result);
        }
        let (bound, _) = bind_evaluated_ref_builtin_args(
            &["search", "replace", "subject", "count"],
            &evaluated,
            false,
        )?;
        let search = required_evaluated_ref_arg(&bound, 0)?.value;
        let replace = required_evaluated_ref_arg(&bound, 1)?.value;
        let subject = required_evaluated_ref_arg(&bound, 2)?.value;
        eval_str_replace_result(name, search, replace, subject, context, values)
    })
}

/// Replaces every non-overlapping occurrence of a needle, over php's four argument shapes.
///
/// php: `$search`, `$replace` and `$subject` are each `array|string`, and the return type
/// follows the SUBJECT — "if `$subject` is an array, then the search and replace is performed
/// with every entry of `$subject`, and the return value is an array as well". Measured on
/// 8.5.10, all with `$search = ['a','b']` unless noted:
///
/// ```text
/// str_replace('a', 'X', 'aba')                 => 'XbX'
/// str_replace(['a','b'], 'X', 'aba')           => 'XXX'    scalar $replace reused per needle
/// str_replace(['a','b'], ['X','Y'], 'aba')     => 'XYX'    positional pairing
/// str_replace(['a','b'], ['X'], 'aba')         => 'XX'     missing replacement is ''
/// str_replace(['a','X'], ['X','Z'], 'a')       => 'Z'      passes are SEQUENTIAL
/// str_replace('a', 'X', ['aa','ba'])           => ['XX','bX']
/// str_replace(['a'], ['X'], ['k'=>'aa'])       => ['k'=>'XX']   subject keys preserved
/// ```
///
/// Only the first line of that table used to work here: every argument went straight through
/// `string_bytes`, so the polyfill-shaped call `str_replace($arr, $arr, $arr)` inside an eval
/// fragment printed three "Array to string conversion" warnings and answered the literal
/// string `"Array"`.
///
/// The sequential ordering is load-bearing and is why this walks the needles over a single
/// running buffer rather than scanning the subject once: an earlier pair's OUTPUT is visible to
/// a later pair's search, which is what makes the fifth line `'Z'` and not `'X'`.
pub(in crate::interpreter) fn eval_str_replace_result(
    name: &str,
    search: RuntimeCellHandle,
    replace: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut replacements = 0usize;
    eval_str_replace_result_counted(
        name,
        search,
        replace,
        subject,
        &mut replacements,
        context,
        values,
    )
}

/// Same as [`eval_str_replace_result`], also counting every replacement made.
///
/// A `$search` or `$replace` that is not an array is converted to a string once, before the
/// subject is walked, as php does while parsing its arguments.
pub(in crate::interpreter) fn eval_str_replace_result_counted(
    name: &str,
    search: RuntimeCellHandle,
    replace: RuntimeCellHandle,
    subject: RuntimeCellHandle,
    replacements: &mut usize,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let search_is_array = eval_is_php_array(search, values)?;
    let replace_is_array = eval_is_php_array(replace, values)?;
    if !search_is_array && replace_is_array {
        eval_throw_type_error(
            &format!(
                "{name}(): Argument #2 ($replace) must be of type string when argument #1 ($search) is a string"
            ),
            context,
            values,
        )?;
    }
    let search = if search_is_array {
        EvalReplaceOperand::Array(search)
    } else {
        EvalReplaceOperand::Bytes(values.string_bytes(search)?)
    };
    let replace = if replace_is_array {
        EvalReplaceOperand::Array(replace)
    } else {
        EvalReplaceOperand::Bytes(values.string_bytes(replace)?)
    };
    if eval_is_php_array(subject, values)? {
        let len = values.array_len(subject)?;
        let mut result = values.assoc_new(len)?;
        for position in 0..len {
            let key = values.array_iter_key(subject, position)?;
            // Storage retains the key and value, so every temporary owner is released.
            let replaced = values.array_get(subject, key).and_then(|element| {
                let replaced = eval_str_replace_scalar_subject(
                    name,
                    &search,
                    &replace,
                    element,
                    replacements,
                    values,
                );
                values.release(element)?;
                replaced
            });
            let stored = replaced.and_then(|replaced| {
                let stored = values.array_set(result, key, replaced);
                values.release(replaced)?;
                stored
            });
            values.release(key)?;
            result = stored?;
        }
        return Ok(result);
    }
    eval_str_replace_scalar_subject(name, &search, &replace, subject, replacements, values)
}

/// One `$search` or `$replace` operand: its bytes, or the array to walk.
enum EvalReplaceOperand {
    Bytes(Vec<u8>),
    Array(RuntimeCellHandle),
}

/// Returns whether `value` is a PHP array; an object is not, even when it can be indexed.
fn eval_is_php_array(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    Ok(matches!(
        values.type_tag(value)?,
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC
    ))
}

/// Applies every search/replacement pair, in order, to one string subject.
fn eval_str_replace_scalar_subject(
    name: &str,
    search: &EvalReplaceOperand,
    replace: &EvalReplaceOperand,
    subject: RuntimeCellHandle,
    replacements: &mut usize,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut current = values.string_bytes(subject)?;
    match (search, replace) {
        (EvalReplaceOperand::Bytes(needle), EvalReplaceOperand::Bytes(replacement)) => {
            current =
                eval_replace_all_in_bytes(name, &current, needle, replacement, replacements)?;
        }
        // Refused with a `TypeError` by the caller.
        (EvalReplaceOperand::Bytes(_), EvalReplaceOperand::Array(_)) => {
            return Err(EvalStatus::RuntimeFatal);
        }
        (EvalReplaceOperand::Array(search), replace) => {
            let search = *search;
            let replace_len = match replace {
                EvalReplaceOperand::Array(replace) => values.array_len(*replace)?,
                EvalReplaceOperand::Bytes(_) => 0,
            };
            let search_len = values.array_len(search)?;
            for position in 0..search_len {
                // php stops converting as soon as the text is empty.
                if current.is_empty() {
                    break;
                }
                let needle = eval_element_bytes(search, position, values)?;
                // php pairs the two arrays POSITIONALLY and ignores their keys, and a needle
                // past the end of `$replace` is replaced with the empty string, not skipped.
                let replacement = match replace {
                    EvalReplaceOperand::Array(replace) if position < replace_len => {
                        eval_element_bytes(*replace, position, values)?
                    }
                    EvalReplaceOperand::Array(_) => Vec::new(),
                    EvalReplaceOperand::Bytes(bytes) => bytes.clone(),
                };
                current = eval_replace_all_in_bytes(
                    name,
                    &current,
                    &needle,
                    &replacement,
                    replacements,
                )?;
            }
        }
    }
    values.string_bytes_value(&current)
}

/// Reads the element at `position` of an array as bytes, releasing the temporary cells.
fn eval_element_bytes(
    array: RuntimeCellHandle,
    position: usize,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    let key = values.array_iter_key(array, position)?;
    let element = values.array_get(array, key);
    values.release(key)?;
    let element = element?;
    let bytes = values.string_bytes(element);
    values.release(element)?;
    bytes
}

/// Replaces every non-overlapping occurrence of one byte needle in one byte subject.
fn eval_replace_all_in_bytes(
    name: &str,
    subject: &[u8],
    search: &[u8],
    replace: &[u8],
    replacements: &mut usize,
) -> Result<Vec<u8>, EvalStatus> {
    // php leaves the subject untouched for an empty needle rather than splicing the
    // replacement between every byte: `str_replace('', 'X', 'ab')` is `'ab'`.
    if search.is_empty() {
        return Ok(subject.to_vec());
    }
    let mut output = Vec::with_capacity(subject.len());
    let mut start = 0;
    while let Some(found) = eval_find_replace_match(name, subject, search, start)? {
        output.extend_from_slice(&subject[start..found]);
        output.extend_from_slice(replace);
        *replacements += 1;
        start = found + search.len();
    }
    output.extend_from_slice(&subject[start..]);
    Ok(output)
}

/// Finds the next replacement match using case-sensitive or ASCII-insensitive comparison.
pub(in crate::interpreter) fn eval_find_replace_match(
    name: &str,
    subject: &[u8],
    search: &[u8],
    start: usize,
) -> Result<Option<usize>, EvalStatus> {
    match name {
        "str_replace" => Ok(super::strstr::eval_find_subslice(subject, search, start)),
        "str_ireplace" => Ok(subject
            .get(start..)
            .and_then(|tail| {
                tail.windows(search.len())
                    .position(|window| window.eq_ignore_ascii_case(search))
            })
            .map(|position| position + start)),
        _ => Err(EvalStatus::UnsupportedConstruct),
    }
}
