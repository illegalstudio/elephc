//! Purpose:
//! Declarative eval registry entry for `fputcsv`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here; formatting and control validation live in the shared
//!   `super::csv` engine.

eval_builtin! {
    contract: "fputcsv",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use crate::interpreter::builtins::collection_builder::{stage_collection_entry, with_collection_cells};
use super::super::super::*;
use super::*;

/// Dispatches direct eval calls for the `fputcsv` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_fputcsv_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_fputcsv(args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `fputcsv` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_fputcsv_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [stream, fields, rest @ ..] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    if rest.len() > 4 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let arg = |index: usize| rest.get(index).copied();
    eval_fputcsv_result(*stream, *fields, arg(0), arg(1), arg(2), arg(3), context, values)
}

/// Evaluates PHP `fputcsv($stream, $fields, $separator, $enclosure, $escape, $eol = "\n")`.
pub(in crate::interpreter) fn eval_builtin_fputcsv(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(2..=6).contains(&args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let mut evaluated = Vec::with_capacity(args.len());
    for arg in args {
        evaluated.push(eval_expr(arg, context, scope, values)?);
    }
    eval_fputcsv_declared_values_result(&evaluated, context, values)
}

/// Formats and writes one CSV record to a materialized stream resource.
#[allow(clippy::too_many_arguments)]
pub(in crate::interpreter) fn eval_fputcsv_result(
    stream: RuntimeCellHandle,
    fields: RuntimeCellHandle,
    separator: Option<RuntimeCellHandle>,
    enclosure: Option<RuntimeCellHandle>,
    escape: Option<RuntimeCellHandle>,
    eol: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let id = eval_stream_resource_id(stream, values)?;
    let controls = super::csv::eval_csv_controls("fputcsv", 3, separator, enclosure, escape, context, values)?;
    let eol = match eol {
        Some(eol) => values.string_bytes(eol)?,
        None => b"\n".to_vec(),
    };
    let output = super::csv::eval_format_csv_record(fields, controls, &eol, values)?;
    match context.stream_resources_mut().write(id, &output) {
        Some(written) => values.int(i64::try_from(written).map_err(|_| EvalStatus::RuntimeFatal)?),
        None => values.bool_value(false),
    }
}
