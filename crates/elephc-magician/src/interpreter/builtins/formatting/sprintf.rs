//! Purpose:
//! Eval registry entry and implementation for `sprintf`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - This file owns the string-returning printf-family implementation.
//! - Echoing and vector-argument variants reuse the byte formatter here because
//!   they are behavior variants of `sprintf`.

use super::super::super::*;
use super::*;

eval_builtin! {
    contract: "sprintf",
    area: Formatting,
    direct: Sprintf,
    values: Sprintf,
}

/// Evaluates direct positional `sprintf()` calls in source order.
pub(in crate::interpreter) fn eval_builtin_sprintf(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut evaluated_args = Vec::with_capacity(args.len());
    for arg in args {
        evaluated_args.push(eval_expr(arg, context, scope, values)?);
    }
    eval_sprintf_result(&evaluated_args, context, values)
}

/// Formats `sprintf()` arguments and returns the resulting PHP string.
pub(in crate::interpreter) fn eval_sprintf_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some((format, format_args)) = evaluated_args.split_first() else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let format = values.string_bytes(*format)?;
    let output = eval_sprintf_bytes(&format, format_args, EvalFormatValues::AfterFormat(1), context, values)?;
    values.string_bytes_value(&output)
}

/// Where a printf-style call took its values from, which decides how PHP reports a missing one.
#[derive(Clone, Copy)]
pub(in crate::interpreter) enum EvalFormatValues {
    /// The arguments after the format; the number counts the format and what precedes it.
    AfterFormat(usize),
    /// The array of `vsprintf()` and its siblings.
    FromArray,
}

impl EvalFormatValues {
    /// Throws PHP's error for a format that needs `needed` values where `supplied` exist.
    fn refuse<T>(
        self,
        needed: usize,
        supplied: usize,
        context: &mut ElephcEvalContext,
        values: &mut impl RuntimeValueOps,
    ) -> Result<T, EvalStatus> {
        match self {
            Self::AfterFormat(leading) => eval_throw_argument_count_error(
                &format!("{} arguments are required, {} given", needed + leading, supplied + leading),
                context,
                values,
            ),
            Self::FromArray => eval_throw_builtin_exception(
                "ValueError",
                &format!("The arguments array must contain {needed} items, {supplied} given"),
                context,
                values,
            ),
        }
    }
}

/// Formats one printf-style byte string through eval runtime value coercions.
///
/// A missing value is reported once the whole format is read, because PHP's message counts every
/// value the format asks for.
pub(in crate::interpreter) fn eval_sprintf_bytes(
    format: &[u8],
    args: &[RuntimeCellHandle],
    source: EvalFormatValues,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<u8>, EvalStatus> {
    let mut output = Vec::new();
    let mut index = 0;
    let mut arg_index = 0;
    while index < format.len() {
        if format[index] != b'%' {
            output.push(format[index]);
            index += 1;
            continue;
        }
        index += 1;
        if format.get(index) == Some(&b'%') {
            output.push(b'%');
            index += 1;
            continue;
        }

        let Some((spec, next_index)) = eval_parse_sprintf_spec(format, index)? else {
            if arg_index > args.len() {
                break;
            }
            return eval_throw_builtin_exception(
                "ValueError", "Missing format specifier at end of string", context, values,
            );
        };
        index = next_index;
        let arg = args.get(arg_index).copied();
        arg_index += 1;
        let Some(arg) = arg else { continue };
        let bytes = eval_format_sprintf_arg(spec, arg, context, values)?;
        output.extend_from_slice(&bytes);
    }
    if arg_index > args.len() {
        return source.refuse(arg_index, args.len(), context, values);
    }
    Ok(output)
}
