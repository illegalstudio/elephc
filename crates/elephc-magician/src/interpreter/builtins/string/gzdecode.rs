//! Purpose:
//! Declarative eval registry entry for `gzdecode`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - The gzip decoder validates input and enforces the optional output limit here.

eval_builtin! {
    contract: "gzdecode",
    area: String,
    direct: Gzip,
    values: Gzip,
}

use super::super::super::*;
use flate2::read::GzDecoder;
use std::io::Read;

/// Evaluates PHP `gzdecode(...)` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_gzdecode(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut evaluated_args = Vec::with_capacity(args.len());
    for arg in args {
        evaluated_args.push(eval_expr(arg, context, scope, values)?);
    }
    eval_gzdecode_result(&evaluated_args, context, values)
}

/// Applies PHP `gzdecode(...)` to already evaluated arguments.
pub(in crate::interpreter) fn eval_gzdecode_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (data, max_length) = match evaluated_args {
        [data] => (*data, None),
        [data, max_length] => (*data, Some(*max_length)),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let data = values.string_bytes(data)?;
    let max_length = match max_length {
        Some(max_length) => eval_int_value(max_length, values)?,
        None => 0,
    };
    if max_length < 0 {
        return eval_throw_builtin_value_error(
            "gzdecode(): Argument #2 ($max_length) must be greater than or equal to 0",
            context,
            values,
        );
    }
    let decoded = if max_length == 0 {
        super::gzcompress::eval_gz_read(GzDecoder::new(data.as_slice()))
    } else {
        let mut decoded = Vec::new();
        let mut reader = GzDecoder::new(data.as_slice()).take(max_length as u64 + 1);
        reader.read_to_end(&mut decoded).map(|_| decoded)
    };
    match decoded {
        Ok(decoded) if max_length == 0 || decoded.len() <= max_length as usize => values.string_bytes_value(&decoded),
        _ => values.bool_value(false),
    }
}
