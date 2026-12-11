//! Purpose:
//! Declarative eval registry entry and implementation for `str_getcsv`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks::{direct, values}` through `StrGetcsv`.
//!
//! Key details:
//! - Parsing and control validation share the `fgetcsv()` engine in
//!   `crate::interpreter::builtins::filesystem::csv`; string mode never reads further lines,
//!   so an unterminated enclosure keeps the rest of the string.
//! - An omitted `$escape` raises PHP 8.4+'s `E_DEPRECATED` notice; an empty string yields `[null]`.

eval_builtin! {
    contract: "str_getcsv",
    area: String,
    direct: StrGetcsv,
    values: StrGetcsv,
}

use super::super::super::*;

/// Evaluates PHP `str_getcsv($string, $separator = ",", $enclosure = "\"", $escape = "\\")`.
pub(in crate::interpreter) fn eval_builtin_str_getcsv(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(1..=4).contains(&args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let operands = args.iter().collect::<Vec<_>>();
    with_eval_operands(&operands, context, scope, values, |operands, context, _, values| {
        eval_str_getcsv_values_result(operands, context, values)
    })
}

/// Applies PHP `str_getcsv()` to already-evaluated arguments.
pub(in crate::interpreter) fn eval_str_getcsv_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [subject, rest @ ..] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    if rest.len() > 3 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let arg = |index: usize| rest.get(index).copied();
    let controls = eval_csv_controls("str_getcsv", 2, arg(0), arg(1), arg(2), context, values)?;
    let record = values.string_bytes(*subject)?;
    let fields = eval_csv_parse(record, controls, || None);
    eval_csv_fields_array(&fields, values)
}
