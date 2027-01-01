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
use super::user_wrapper_streams::{close_user_wrapper_stream, eval_user_wrapper_write_bytes};

/// Reads a full userspace-wrapper path into a PHP string cell.
pub(in crate::interpreter) fn eval_user_wrapper_file_get_contents_result(
    path: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some((id, opened)) = eval_user_wrapper_open_file_path(path, "r", context, values)? else {
        return Ok(None);
    };
    if values.type_tag(opened)? != EVAL_TAG_RESOURCE {
        return Ok(Some(opened));
    }
    let result = match eval_user_wrapper_stream_get_contents_result(id, None, None, context, values)?
    {
        Some(result) => result,
        None => values.bool_value(false)?,
    };
    eval_user_wrapper_close_one_shot(id, context, values)?;
    Ok(Some(result))
}

/// Streams one userspace-wrapper path to eval output and returns the byte count.
pub(in crate::interpreter) fn eval_user_wrapper_readfile_result(
    path: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some((id, opened)) = eval_user_wrapper_open_file_path(path, "r", context, values)? else {
        return Ok(None);
    };
    if values.type_tag(opened)? != EVAL_TAG_RESOURCE {
        return Ok(Some(opened));
    }
    let result = match eval_user_wrapper_stream_get_contents_result(id, None, None, context, values)?
    {
        Some(result) => result,
        None => values.bool_value(false)?,
    };
    if values.type_tag(result)? != EVAL_TAG_STRING {
        eval_user_wrapper_close_one_shot(id, context, values)?;
        return Ok(Some(result));
    }
    let bytes = values.string_bytes(result)?;
    values.echo(result)?;
    eval_user_wrapper_close_one_shot(id, context, values)?;
    values
        .int(i64::try_from(bytes.len()).map_err(|_| EvalStatus::RuntimeFatal)?)
        .map(Some)
}

/// A one-shot write succeeds only if the wrapper accepts the entire payload.
pub(in crate::interpreter) fn eval_user_wrapper_file_put_contents_result(
    path: &str,
    data: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some((id, opened)) = eval_user_wrapper_open_file_path(path, "w", context, values)? else {
        return Ok(None);
    };
    if values.type_tag(opened)? != EVAL_TAG_RESOURCE {
        return Ok(Some(opened));
    }
    let written = write_wrapper_contents(id, data, context, values);
    // PHP skips stream_close when stream_write throws. Keep the original exception pending.
    let closed = close_user_wrapper_stream(id, written.is_ok(), context, values);
    let released = values.release(opened);
    let complete = written?;
    closed?;
    released?;
    if complete {
        values.int(i64::try_from(data.len()).map_err(|_| EvalStatus::RuntimeFatal)?).map(Some)
    } else {
        values.bool_value(false).map(Some)
    }
}

/// Returns whether the wrapper accepted all bytes before it stopped making progress.
fn write_wrapper_contents(
    id: i64,
    mut remaining: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    while !remaining.is_empty() {
        // PHP streams hand a wrapper up to 8 KiB at a time and retry a partial write.
        let chunk = &remaining[..remaining.len().min(8192)];
        let Some(written) = eval_user_wrapper_write_bytes(id, chunk, context, values)? else {
            break;
        };
        if written <= 0 {
            break;
        }
        remaining = &remaining[(written as usize).min(chunk.len())..];
    }
    Ok(remaining.is_empty())
}

/// Opens one userspace-wrapper file path and returns its resource id and cell.
fn eval_user_wrapper_open_file_path(
    path: &str,
    mode: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(i64, RuntimeCellHandle)>, EvalStatus> {
    let mut scope = ElephcEvalScope::new();
    let Some(opened) = eval_user_wrapper_fopen_result(path, mode, context, &mut scope, values)?
    else {
        return Ok(None);
    };
    if values.type_tag(opened)? != EVAL_TAG_RESOURCE {
        return Ok(Some((-1, opened)));
    }
    let id = eval_user_wrapper_file_resource_id(opened, values)?;
    Ok(Some((id, opened)))
}

/// Closes a one-shot wrapper stream and releases the close result cell.
fn eval_user_wrapper_close_one_shot(
    id: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if id < 0 {
        return Ok(());
    }
    if let Some(closed) = eval_user_wrapper_fclose_result(id, context, values)? {
        values.release(closed)?;
    }
    Ok(())
}

/// Converts a PHP resource cell into eval's zero-based stream resource id.
fn eval_user_wrapper_file_resource_id(
    stream: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    eval_resource_payload(stream, values)
}
