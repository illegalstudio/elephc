//! Purpose:
//! Shared rules for builtins that eval runs on their compiled runtime routine.
//!
//! Called from:
//! - The native-function binder, for every registered internal function.
//! - The alias hooks, which report the same contract deprecation before forwarding.
//!
//! Key details:
//! - A runtime-bridge builtin has no `eval_builtin!` binding. Its eval host registers the
//!   builtin's callable wrapper in the native-function catalog, so a call reaches it through
//!   the ordinary native-function path with `is_internal()` set.
//! - These helpers give that path PHP's internal-function behavior: the contract
//!   deprecation, the `null` to scalar coercion, and the internal arity wording.

use super::super::*;
use super::{eval_dispatch_php_error, E_DEPRECATED};

/// Recognizes the builtins the eval host registers through the runtime bridge.
pub(in crate::interpreter) fn eval_runtime_bridge_builtin_name(name: &str) -> bool {
    elephc_builtin_contract::eval_runtime_bridge_names()
        .binary_search(&name)
        .is_ok()
}

/// Raises `E_DEPRECATED` when the builtin contract is deprecated under the active eval profile.
///
/// The message has php-src's shape: `Function <name>() is deprecated since <x.y>`, then
/// `, <reason>` when the stub names one.
pub(in crate::interpreter) fn eval_report_builtin_deprecation(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(deprecation) = elephc_builtin_contract::lookup(name).and_then(|c| c.deprecation)
    else {
        return Ok(());
    };
    let Some(since) = deprecation.since else {
        return Ok(());
    };
    if crate::eval_php_profile::eval_php_version_id() < since.version_id()
        || context.deprecations_silenced()
    {
        return Ok(());
    }
    let Some(message) = deprecation.function_message(name) else {
        return Ok(());
    };
    eval_dispatch_php_error(&message, E_DEPRECATED, context, values)?;
    Ok(())
}

/// Coerces `null` passed to a non-nullable scalar parameter of an internal function.
///
/// PHP accepts it in weak mode with `E_DEPRECATED` (`levenshtein(): Passing null to parameter
/// #1 ($string1) of type string is deprecated`) and converts it like a cast. A user function
/// throws a `TypeError` instead, so the caller applies this to internal functions only.
/// Returns `None` when the rule does not apply and the ordinary type check should decide.
pub(in crate::interpreter) fn eval_internal_null_argument(
    callee: &str,
    number: usize,
    parameter: Option<&str>,
    param_type: &EvalParameterType,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if context.strict_types()
        || param_type.allows_null()
        || param_type.is_intersection()
        || values.type_tag(value)? != EVAL_TAG_NULL
    {
        return Ok(None);
    }
    let label = match param_type.variants() {
        [EvalParameterTypeVariant::String] => "string",
        [EvalParameterTypeVariant::Int] => "int",
        [EvalParameterTypeVariant::Float] => "float",
        [EvalParameterTypeVariant::Bool] => "bool",
        _ => return Ok(None),
    };
    if crate::eval_php_profile::eval_reports_conversion_deprecations() {
        let parameter = parameter.map(|name| format!(" (${name})")).unwrap_or_default();
        eval_dispatch_php_error(
            &format!(
                "{callee}(): Passing null to parameter #{number}{parameter} of type {label} is deprecated"
            ),
            E_DEPRECATED,
            context,
            values,
        )?;
    }
    match label {
        "string" => values.cast_string(value),
        "int" => values.cast_int(value),
        "float" => values.cast_float(value),
        _ => values.cast_bool(value),
    }
    .map(Some)
}

/// Words PHP's `ArgumentCountError` for an internal function given `passed` arguments.
///
/// Returns `None` when the count is accepted. `max` is `None` for a variadic function.
pub(in crate::interpreter) fn eval_internal_arity_refusal(
    name: &str,
    required: usize,
    max: Option<usize>,
    passed: usize,
) -> Option<String> {
    EvalBuiltinArity::ranged(required, max).refusal(name, passed)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Verifies bridge builtins are recognized by name and interpreter builtins are not.
    #[test]
    fn runtime_bridge_builtins_are_recognized_by_name() {
        assert!(eval_runtime_bridge_builtin_name("levenshtein"));
        assert!(eval_runtime_bridge_builtin_name("version_compare"));
        assert!(!eval_runtime_bridge_builtin_name("strlen"));
        assert!(!eval_runtime_bridge_builtin_name("Levenshtein"));
    }

    /// Verifies the refusals use the wording of PHP's internal parameter parser.
    #[test]
    fn internal_arity_refusals_use_php_internal_wording() {
        assert_eq!(
            eval_internal_arity_refusal("levenshtein", 2, Some(5), 1).as_deref(),
            Some("levenshtein() expects at least 2 arguments, 1 given")
        );
        assert_eq!(
            eval_internal_arity_refusal("levenshtein", 2, Some(5), 6).as_deref(),
            Some("levenshtein() expects at most 5 arguments, 6 given")
        );
        assert_eq!(
            eval_internal_arity_refusal("strcoll", 2, Some(2), 1).as_deref(),
            Some("strcoll() expects exactly 2 arguments, 1 given")
        );
        assert_eq!(eval_internal_arity_refusal("levenshtein", 2, Some(5), 3), None);
        assert_eq!(eval_internal_arity_refusal("sprintf", 1, None, 9), None);
    }
}
