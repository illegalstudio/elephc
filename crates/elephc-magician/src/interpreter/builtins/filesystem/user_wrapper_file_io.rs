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
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};
use elephc_memoir::runtime_owners::RuntimeOwnerReplacement;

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
        let replacement = RuntimeOwnerReplacement::new(result);
        let result = with_runtime_owners(&replacement, || {
            let result = (|| {
                let result = replacement.borrowed();
                if values.type_tag(result)? != EVAL_TAG_STRING {
                    return Ok(result);
                }
                let bytes = values.string_bytes(result)?;
                values.echo(result)?;
                let length = i64::try_from(bytes.len()).map_err(|_| EvalStatus::RuntimeFatal)?;
                values.int(length)
            })();
            replacement.finish(result, values, |values, cell| values.retain(cell), |values, cell| values.release(cell))
        })?;
        Ok(Some(result))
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
    let result = match result {
        Ok(Some(result)) => RuntimeOwnerSlot::new(result),
        Ok(None) => RuntimeOwnerSlot::empty(),
        Err(status) => {
            let released = eval_retire_user_wrapper_stream(
                id, UserWrapperRetirement::Discard, context, values,
            );
            return Err(released.err().unwrap_or(status));
        }
    };
    with_runtime_owners(&result, || {
        let closed = eval_retire_user_wrapper_stream(
            id, UserWrapperRetirement::Close, context, values,
        );
        if result.is_empty() {
            closed?;
            return values.bool_value(false).map(Some);
        }
        result.finish(closed.map(|_| ()), |cell| values.release(cell)).map(Some)
    })
}
