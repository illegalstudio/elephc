//! Purpose:
//! Declarative eval registry entry for `fgetcsv`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here; parsing and control validation live in the shared
//!   `super::csv` engine that `str_getcsv()` also uses.

eval_builtin! {
    contract: "fgetcsv",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use crate::interpreter::builtins::collection_builder::EvalArrayBuilder;
use super::super::super::*;
use super::*;

/// Dispatches direct eval calls for the `fgetcsv` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_fgetcsv_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_fgetcsv(args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `fgetcsv` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_fgetcsv_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [stream, rest @ ..] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    if rest.len() > 4 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let arg = |index: usize| rest.get(index).copied();
    eval_fgetcsv_result(*stream, arg(0), arg(1), arg(2), arg(3), context, values)
}

/// Evaluates PHP `fgetcsv($stream, $length = null, $separator = ",", $enclosure = "\"", $escape = "\\")`.
pub(in crate::interpreter) fn eval_builtin_fgetcsv(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(1..=5).contains(&args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let mut evaluated = Vec::with_capacity(args.len());
    for arg in args {
        evaluated.push(eval_expr(arg, context, scope, values)?);
    }
    eval_fgetcsv_declared_values_result(&evaluated, context, values)
}

/// Reads and parses one CSV record from a materialized stream resource.
///
/// Controls are validated (and the `$escape` deprecation raised) before `$length`, as in
/// php-src. An enclosure left open at the line end pulls further lines without a limit.
pub(in crate::interpreter) fn eval_fgetcsv_result(
    stream: RuntimeCellHandle,
    length: Option<RuntimeCellHandle>,
    separator: Option<RuntimeCellHandle>,
    enclosure: Option<RuntimeCellHandle>,
    escape: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let id = eval_stream_resource_id(stream, values)?;
    let controls = super::csv::eval_csv_controls("fgetcsv", 3, separator, enclosure, escape, context, values)?;
    let length = match length {
        Some(length) if values.type_tag(length)? != EVAL_TAG_NULL => eval_int_value(length, values)?,
        _ => 0,
    };
    if !(0..i64::MAX).contains(&length) {
        return eval_throw_builtin_value_error(
            &format!("fgetcsv(): Argument #2 ($length) must be between 0 and {}", i64::MAX - 1),
            context,
            values,
        );
    }
    let limit = if length == 0 {
        usize::MAX
    } else {
        usize::try_from(length).map_err(|_| EvalStatus::RuntimeFatal)?
    };
    let streams = context.stream_resources_mut();
    let Some(line) = streams.read_line(id, limit, None, true, true) else {
        return values.bool_value(false);
    };
    if line.is_empty() {
        return values.bool_value(false);
    }
    let fields = super::csv::eval_csv_parse(line, controls, || {
        streams.read_line(id, usize::MAX, None, true, true)
    });
    super::csv::eval_csv_fields_array(&fields, values)
}
