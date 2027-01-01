//! Purpose:
//! Shared stream argument coercions for eval filesystem stream builtins.
//!
//! Called from:
//! - Leaf filesystem stream builtin files that need stream-resource coercions.
//!
//! Key details:
//! - Every stream builtin resolves its argument here, which is where a stream of the compiled
//!   program (`STDERR`, a handle opened outside eval) becomes usable.
//! - Runtime resource payloads are zero-based keys into `EvalStreamResources`.
//!   They are NOT recoverable from the PHP-visible resource id: that id comes
//!   from the runtime's own mint-on-demand registry and is deliberately
//!   independent of the payload. Always go through `eval_resource_payload()`.

use super::super::host_streams::eval_write_host_stream_bytes;
use super::super::super::*;

/// Converts a runtime resource cell into eval's zero-based stream id.
pub(in crate::interpreter) fn eval_stream_resource_id(
    stream: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let id = eval_resource_payload(stream, values)?;
    context.stream_resources_mut().adopt_host_stream(id);
    Ok(id)
}

/// Returns the id of a stream for a builtin that acts on its descriptor without moving bytes.
pub(in crate::interpreter) fn eval_stream_descriptor_id(
    stream: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    let id = eval_resource_payload(stream, values)?;
    context.stream_resources_mut().adopt_host_descriptor(id);
    Ok(id)
}

/// Writes bytes to a stream and reports the outcome of the OS write, `None` for an unknown id.
///
/// `php://output` joins the program's output, so an active output buffer receives the bytes.
pub(in crate::interpreter) fn eval_write_stream_bytes(
    id: i64,
    data: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<Result<usize, i32>>, EvalStatus> {
    // Bytes for a transformed program stream go through the compiled writer.
    if crate::stream_resources::is_transformed_host_stream(id) {
        return eval_write_host_stream_bytes(id, data, context, values);
    }
    if !context.stream_resources().writes_program_output(id) {
        return Ok(context.stream_resources_mut().write_reporting_errno(id, data));
    }
    eval_echo_bytes(data, values)?;
    Ok(Some(Ok(data.len())))
}

/// Echoes raw bytes through the program's output.
pub(in crate::interpreter) fn eval_echo_bytes(
    data: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let text = values.string_bytes_value(data)?;
    let echoed = values.echo(text);
    values.release(text)?;
    echoed
}

/// Converts a stream length argument into a non-negative `usize`.
pub(in crate::interpreter) fn eval_nonnegative_usize(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<usize, EvalStatus> {
    let value = eval_int_value(value, values)?;
    usize::try_from(value).map_err(|_| EvalStatus::RuntimeFatal)
}

/// Converts an optional stream length where null and -1 mean "read all".
pub(in crate::interpreter) fn eval_optional_stream_length(
    value: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<usize>, EvalStatus> {
    let Some(value) = value else {
        return Ok(None);
    };
    if values.type_tag(value)? == EVAL_TAG_NULL {
        return Ok(None);
    }
    let value = eval_int_value(value, values)?;
    if value == -1 {
        return Ok(None);
    }
    Ok(Some(
        usize::try_from(value).map_err(|_| EvalStatus::RuntimeFatal)?,
    ))
}

/// Converts an optional absolute stream offset where null and -1 mean no seek.
pub(in crate::interpreter) fn eval_optional_stream_offset(
    value: Option<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<i64>, EvalStatus> {
    let Some(value) = value else {
        return Ok(None);
    };
    if values.type_tag(value)? == EVAL_TAG_NULL {
        return Ok(None);
    }
    let value = eval_int_value(value, values)?;
    if value < 0 {
        Ok(None)
    } else {
        Ok(Some(value))
    }
}

/// Converts one runtime cell to a UTF-8 string for stream mode arguments.
pub(in crate::interpreter) fn eval_stream_string(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let bytes = values.string_bytes(value)?;
    Ok(String::from_utf8_lossy(&bytes).into_owned())
}

