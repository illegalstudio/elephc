//! Purpose:
//! Applies PHP's parameter types to the arguments of `header()`, `header_remove()` and
//! `http_response_code()` before they reach the shared runtime, which casts what it is given.
//!
//! Called from:
//! - `crate::interpreter::builtins::registry` ahead of the shared runtime call.
//!
//! Key details:
//! - The calling code's `strict_types` decides between an exact type and PHP's coercions.
//! - A refused value throws `TypeError` before the response changes.
//! - Conversion deprecations go through the protected dispatch, so a throwing error handler
//!   reaches the fragment's own `catch`.

use super::super::super::*;
use elephc_builtin_contract::RuntimeBuiltinId;

/// PHP's `E_DEPRECATED` level.
const E_DEPRECATION: i64 = 8192;

/// The declared type of one response parameter.
#[derive(Clone, Copy)]
enum Declared {
    String,
    NullableString,
    Bool,
    Int,
}

/// The converted arguments of one call: `args` goes to the runtime, `owned` is released after it.
pub(in crate::interpreter) struct ResponseArguments {
    pub(in crate::interpreter) args: Vec<RuntimeCellHandle>,
    pub(in crate::interpreter) owned: Vec<RuntimeCellHandle>,
}

/// Returns the checked arguments of a response builtin, or `None` for any other builtin.
pub(in crate::interpreter) fn eval_response_arguments(
    id: RuntimeBuiltinId,
    args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<ResponseArguments>, EvalStatus> {
    let (name, parameters): (&str, &[(&str, Declared)]) = match id {
        RuntimeBuiltinId::Header => (
            "header",
            &[("header", Declared::String), ("replace", Declared::Bool), ("response_code", Declared::Int)],
        ),
        RuntimeBuiltinId::HeaderRemove => ("header_remove", &[("name", Declared::NullableString)]),
        RuntimeBuiltinId::HttpResponseCode => ("http_response_code", &[("response_code", Declared::Int)]),
        _ => return Ok(None),
    };
    let mut checked = ResponseArguments { args: args.to_vec(), owned: Vec::new() };
    for (index, (&value, &(parameter, declared))) in args.iter().zip(parameters).enumerate() {
        match eval_response_argument(name, index + 1, parameter, declared, value, context, values) {
            Ok(Some(converted)) => {
                checked.args[index] = converted;
                checked.owned.push(converted);
            }
            Ok(None) => {}
            Err(status) => {
                for cell in checked.owned {
                    values.release(cell)?;
                }
                return Err(status);
            }
        }
    }
    Ok(Some(checked))
}

/// Checks one argument against its declared type, returning the cell that replaces it, if any.
fn eval_response_argument(
    name: &str,
    number: usize,
    parameter: &str,
    declared: Declared,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if let Declared::Int = declared {
        let integer = eval_response_int(name, number, parameter, value, context, values)?;
        return values.int(integer).map(Some);
    }
    let tag = values.type_tag(value)?;
    let strict = context.strict_types();
    let expected = match declared {
        Declared::Bool => "bool",
        Declared::NullableString => "?string",
        _ => "string",
    };
    let accepted = match tag {
        EVAL_TAG_NULL if matches!(declared, Declared::NullableString) => true,
        EVAL_TAG_NULL if !strict => {
            eval_response_null_deprecation(name, number, parameter, expected, context, values)?;
            true
        }
        EVAL_TAG_BOOL => !strict || matches!(declared, Declared::Bool),
        EVAL_TAG_STRING => !strict || !matches!(declared, Declared::Bool),
        EVAL_TAG_INT | EVAL_TAG_FLOAT => !strict,
        EVAL_TAG_OBJECT if !strict && !matches!(declared, Declared::Bool) => {
            // Throws PHP's conversion error itself for a class without `__toString()`.
            if eval_object_has_to_string(value, context, values)? {
                return eval_string_context_value(value, context, values).map(Some);
            }
            false
        }
        _ => false,
    };
    if accepted {
        return Ok(None);
    }
    let given = eval_given_type_name(value, context, values)?;
    eval_throw_type_error(
        &format!("{name}(): Argument #{number} (${parameter}) must be of type {expected}, {given} given"),
        context,
        values,
    )
}

/// Applies PHP's `int` parameter rules, raising the coercive mode's deprecations where the
/// fragment can catch what an error handler throws.
fn eval_response_int(
    name: &str,
    number: usize,
    parameter: &str,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    if !context.strict_types() {
        let tag = values.type_tag(value)?;
        if tag == EVAL_TAG_NULL {
            eval_response_null_deprecation(name, number, parameter, "int", context, values)?;
            return Ok(0);
        }
        if tag == EVAL_TAG_FLOAT || tag == EVAL_TAG_STRING {
            let text = String::from_utf8_lossy(&values.string_bytes(value)?).into_owned();
            // PHP numeric strings also accept vertical tab, unlike Rust's ASCII whitespace set.
            let numeric = text.trim_matches([' ', '\t', '\n', '\r', '\u{b}', '\u{c}']);
            let fraction = numeric.parse::<f64>().ok().filter(|float| {
                float.fract() != 0.0 && *float >= i64::MIN as f64 && *float < -(i64::MIN as f64)
            });
            if let Some(float) = fraction {
                let source = if tag == EVAL_TAG_FLOAT {
                    format!("float {text}")
                } else {
                    format!("float-string \"{text}\"")
                };
                if crate::eval_php_profile::eval_reports_conversion_deprecations() {
                    eval_dispatch_php_error(
                        &format!("Implicit conversion from {source} to int loses precision"),
                        E_DEPRECATION,
                        context,
                        values,
                    )?;
                }
                return Ok(float.trunc() as i64);
            }
        }
    }
    eval_int_param(value, name, number, parameter, context, values)
}

/// Raises PHP's deprecation for a `null` given to a non-nullable parameter.
fn eval_response_null_deprecation(
    name: &str,
    number: usize,
    parameter: &str,
    expected: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if !crate::eval_php_profile::eval_reports_conversion_deprecations() {
        return Ok(());
    }
    eval_dispatch_php_error(
        &format!("{name}(): Passing null to parameter #{number} (${parameter}) of type {expected} is deprecated"),
        E_DEPRECATION,
        context,
        values,
    )?;
    Ok(())
}
