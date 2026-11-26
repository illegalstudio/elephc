//! Purpose:
//! Eval registry entry and implementation for `function_exists`.
//!
//! Called from:
//! - `crate::interpreter::builtins::symbols`.
//!
//! Key details:
//! - Procedural date/time aliases stay visible to eval because static name
//!   resolver rewrites do not run inside runtime eval fragments.

eval_builtin! {
    contract: "function_exists",
    area: Symbols,
    direct: Symbols,
    values: Symbols,
}

use super::super::super::*;

const EVAL_DATE_PROCEDURAL_ALIAS_FUNCTIONS: &[&str] = &[
    "cal_days_in_month",
    "cal_from_jd",
    "cal_info",
    "cal_to_jd",
    "date_add",
    "date_create",
    "date_create_from_format",
    "date_create_immutable",
    "date_create_immutable_from_format",
    "date_date_set",
    "date_diff",
    "date_format",
    "date_get_last_errors",
    "date_interval_create_from_date_string",
    "date_interval_format",
    "date_isodate_set",
    "date_modify",
    "date_offset_get",
    "date_parse",
    "date_parse_from_format",
    "date_sub",
    "date_sun_info",
    "date_sunrise",
    "date_sunset",
    "date_time_set",
    "date_timestamp_get",
    "date_timestamp_set",
    "date_timezone_get",
    "date_timezone_set",
    "easter_date",
    "easter_days",
    "frenchtojd",
    "gettimeofday",
    "gmstrftime",
    "gregoriantojd",
    "idate",
    "jddayofweek",
    "jdmonthname",
    "jdtofrench",
    "jdtogregorian",
    "jdtojewish",
    "jdtojulian",
    "jdtounix",
    "jewishtojd",
    "juliantojd",
    "mktime",
    "gmmktime",
    "strftime",
    "strptime",
    "timezone_abbreviations_list",
    "timezone_identifiers_list",
    "timezone_location_get",
    "timezone_name_from_abbr",
    "timezone_name_get",
    "timezone_offset_get",
    "timezone_open",
    "timezone_transitions_get",
    "timezone_version_get",
    "unixtojd",
];

/// Evaluates direct `function_exists(...)` calls inside an eval fragment.
pub(in crate::interpreter) fn eval_function_exists_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_function_exists(args, context, scope, values)
}

/// Evaluates materialized `function_exists(...)` arguments.
pub(in crate::interpreter) fn eval_function_exists_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [value] => eval_function_exists_result(*value, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Owns the direct function-name argument through probing and releases it on success or failure.
pub(in crate::interpreter) fn eval_builtin_function_exists(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [value] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};

    let value = RuntimeOwnerSlot::new(eval_owned_expr(value, context, scope, values)?);
    let result = RuntimeOwnerSlot::empty();
    with_runtime_owners(&(&value, &result), || {
        let operation = eval_function_exists_result(value.borrowed(), context, values).map(|cell| {
            result.replace(Some(cell));
        });
        let cleanup = eval_release_value(context, values, value.take());
        result.finish(operation.and(cleanup), |result| {
            eval_release_value(context, values, result)
        })
    })
}

/// Evaluates `function_exists()` from one materialized function-name argument.
pub(in crate::interpreter) fn eval_function_exists_result(
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let name = eval_function_probe_name(value, values)?;
    let exists = eval_function_probe_exists(context, &name);
    values.bool_value(exists)
}

/// Returns true when a PHP function name is visible to eval builtin probes.
pub(in crate::interpreter) fn eval_function_probe_exists(
    context: &ElephcEvalContext,
    name: &str,
) -> bool {
    if name.starts_with("__elephc_") {
        return false;
    }
    // The version filter is applied to the BUILTIN arm only: a user-declared function with
    // one of these names (which PHP allows precisely because the extension function does not
    // exist on that profile) must still be reported. The xml surface is filtered the same
    // way: its names exist only when the host program linked the bridge.
    // The curl_file_create binding forwards to a registered host function, found by has_function.
    !name.contains("::")
        && (context.has_function(name)
            || (eval_php_visible_builtin_exists(name)
                && !eval_builtin_hidden_by_php_version(name)
                && eval_xml_builtin_linked(context, name)
                && eval_fileinfo_builtin_linked(context, name)
                && eval_locale_builtin_linked(context, name)
                && eval_tidy_builtin_linked(context, name)
                && name != "curl_file_create"
                && eval_filter_builtin_linked(context, name)
                && eval_ftp_builtin_linked(context, name))
            || eval_date_procedural_alias_exists(name)
            || eval_opcache_configuration_function_exists(name)
            || eval_opcache_reset_function_exists(name)
            || eval_opcache_get_status_function_exists(name)
            || eval_opcache_file_function_exists(name))
}

/// Returns the procedural date/time alias names the eval dispatcher accepts
/// without declarative registry entries (documentation metadata surface).
pub(in crate::interpreter) fn eval_date_procedural_alias_names() -> &'static [&'static str] {
    EVAL_DATE_PROCEDURAL_ALIAS_FUNCTIONS
}

/// Returns true for DateTime/calendar/timezone aliases that static elephc desugars.
fn eval_date_procedural_alias_exists(name: &str) -> bool {
    let bare = name.rsplit('\\').next().unwrap_or("");
    EVAL_DATE_PROCEDURAL_ALIAS_FUNCTIONS.contains(&bare)
}

/// Reads and normalizes a function-probe string argument.
fn eval_function_probe_name(
    name: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let name = values.string_bytes(name)?;
    let name = String::from_utf8(name).map_err(|_| EvalStatus::RuntimeFatal)?;
    Ok(name.trim_start_matches('\\').to_ascii_lowercase())
}
