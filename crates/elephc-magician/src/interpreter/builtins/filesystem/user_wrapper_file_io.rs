//! Purpose:
//! Dispatches one-shot file I/O builtins through eval userspace stream wrappers.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem::file`, `file_get_contents`,
//!   `readfile`, and `file_put_contents` for one-shot wrapper I/O.
//!
//! Key details:
//! - These helpers open a temporary wrapper stream, perform the requested read or
//!   write through stream methods, and close the wrapper resource before returning.

use super::super::super::*;
use super::user_wrapper_streams::{
    UserWrapperOpen, UserWrapperRetirement, eval_open_user_wrapper_stream,
    eval_retire_user_wrapper_stream,
};
use crate::runtime_hooks::owner_frames::{
    ResultErrorPrecedence, RuntimeOwnerSlot, finish_runtime_result, with_replaced_runtime_cell,
};

/// Reads a full userspace-wrapper path into a PHP string cell.
pub(in crate::interpreter) fn eval_user_wrapper_file_get_contents_result(
    path: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    with_user_wrapper_file(path, "r", context, values, |id, context, values| {
        eval_user_wrapper_stream_get_contents_result(id, None, None, context, values)
    })
}

/// Streams one userspace-wrapper path to eval output and returns the byte count.
pub(in crate::interpreter) fn eval_user_wrapper_readfile_result(
    path: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    with_user_wrapper_file(path, "r", context, values, |id, context, values| {
        let Some(result) =
            eval_user_wrapper_stream_get_contents_result(id, None, None, context, values)?
        else {
            return Ok(None);
        };
        with_replaced_runtime_cell(
            result,
            values,
            |values, result| {
                if values.type_tag(result)? != EVAL_TAG_STRING {
                    return Ok(Some(result));
                }
                let bytes = values.string_bytes(result)?;
                values.echo(result)?;
                let length = i64::try_from(bytes.len()).map_err(|_| EvalStatus::RuntimeFatal)?;
                values.int(length).map(Some)
            },
            |values, cell| values.retain(cell),
            |values, cell| values.release(cell),
        )
    })
}

/// Writes bytes to one userspace-wrapper path and returns the wrapper byte count.
pub(in crate::interpreter) fn eval_user_wrapper_file_put_contents_result(
    path: &str,
    data: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    with_user_wrapper_file(path, "w", context, values, |id, context, values| {
        eval_user_wrapper_fwrite_result(id, data, context, values)
    })
}

/// Runs one operation on an internal wrapper stream and roots its result through close.
fn with_user_wrapper_file<V: RuntimeValueOps>(
    path: &str,
    mode: &str,
    context: &mut ElephcEvalContext,
    values: &mut V,
    operation: impl FnOnce(
        i64, &mut ElephcEvalContext, &mut V,
    ) -> Result<Option<RuntimeCellHandle>, EvalStatus>,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let mut scope = ElephcEvalScope::new();
    let id = match eval_open_user_wrapper_stream(path, mode, context, &mut scope, values)? {
        UserWrapperOpen::NoMatch => return Ok(None),
        UserWrapperOpen::Rejected => return values.bool_value(false).map(Some),
        UserWrapperOpen::Open(id) => id,
    };
    let result = operation(id, context, values);
    let (retirement, precedence) = if result.is_ok() {
        (UserWrapperRetirement::Close, ResultErrorPrecedence::Operation)
    } else {
        (UserWrapperRetirement::Discard, ResultErrorPrecedence::Cleanup)
    };
    let result = finish_runtime_result(
        result.map(|value| value.map(RuntimeOwnerSlot::new)),
        precedence,
        values,
        |values| eval_retire_user_wrapper_stream(id, retirement, context, values).map(|_| ()),
        |values, result| {
            result.and_then(|owner| owner.take_optional())
                .filter(|cell| !cell.is_borrowed())
                .map_or(Ok(()), |cell| values.release(cell))
        },
    )?;
    match result.and_then(|owner| owner.take_optional()) {
        Some(cell) => Ok(Some(cell)),
        None => values.bool_value(false).map(Some),
    }
}
