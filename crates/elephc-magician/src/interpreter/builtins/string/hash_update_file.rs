//! Purpose:
//! Declarative eval registry entry for `hash_update_file`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - The file is read from the local filesystem; `$stream_context` is accepted and
//!   has no effect on a local read.

eval_builtin! {
    contract: "hash_update_file",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::hash_support::*;

/// Applies PHP `hash_update_file($context, $filename, $stream_context = null)`.
pub(in crate::interpreter) fn eval_hash_update_file_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (hash_context, filename) = match evaluated_args {
        [hash_context, filename] | [hash_context, filename, _] => (*hash_context, *filename),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let id = eval_hash_live_context("hash_update_file", hash_context, context, values)?;
    let Some(data) = eval_hash_read_file("hash_update_file", 2, filename, context, values)? else {
        return values.bool_value(false);
    };
    values.bool_value(context.stream_resources_mut().update_hash_context(id, &data))
}
