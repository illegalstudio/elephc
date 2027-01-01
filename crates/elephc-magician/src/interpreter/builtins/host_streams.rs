//! Purpose:
//! Serves a stream builtin on a handle of the compiled program that eval cannot read itself:
//! a directory, or a stream behind a filter, a TLS session or a read-ahead buffer.
//!
//! Called from:
//! - `super::registry`, before a builtin implementation runs on evaluated arguments.
//!
//! Key details:
//! - The eval host registers the builtin's compiled routine under a reserved catalog name, so
//!   the call runs exactly what compiled code runs on the same resource.
//! - Only handles the runtime reports as transformed take this path; every other stream stays
//!   with Magician's own implementation.

use super::super::*;
use elephc_memory_contract::Charge;

/// Returns whether a builtin has a compiled routine for the program's own handles.
pub(in crate::interpreter) fn eval_host_stream_builtin(name: &str) -> bool {
    elephc_builtin_contract::eval_host_stream_names()
        .binary_search(&name)
        .is_ok()
}

/// Runs `name` on its compiled routine when an argument is a transformed program handle.
///
/// Returns `None` when Magician serves the call itself.
pub(in crate::interpreter) fn eval_host_stream_call(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !eval_host_stream_builtin(name) {
        return Ok(None);
    }
    // The handle is always among the first two operands.
    let mut transformed = false;
    for &argument in evaluated_args.iter().take(2) {
        if values.type_tag(argument)? == EVAL_TAG_RESOURCE {
            let payload = eval_resource_payload(argument, values)?;
            transformed |= crate::stream_resources::is_transformed_host_stream(payload);
        }
    }
    if !transformed {
        return Ok(None);
    }
    // The compiled line reader takes no length, so a bounded read is assembled byte by byte.
    if name == "fgets" && evaluated_args.len() == 2 {
        if values.type_tag(evaluated_args[1])? != EVAL_TAG_NULL {
            return eval_host_stream_bounded_line(evaluated_args, context, values);
        }
        return eval_host_stream_call(name, &evaluated_args[..1], context, values);
    }
    // The compiled writer takes no length either: the data is cut before it is handed over.
    if name == "fwrite" && evaluated_args.len() == 3 {
        if values.type_tag(evaluated_args[2])? == EVAL_TAG_NULL {
            return eval_host_stream_routine(name, &evaluated_args[..2], context, values);
        }
        let length = eval_int_value(evaluated_args[2], values)?.max(0) as usize;
        let mut data = values.string_bytes(evaluated_args[1])?;
        data.truncate(length);
        let _charge = Charge::new(data.len()).ok_or(EvalStatus::RuntimeFatal)?;
        let data = values.string_bytes_value(&data)?;
        let result = eval_host_stream_routine(name, &[evaluated_args[0], data], context, values);
        eval_release_value(context, values, data)?;
        return result;
    }
    // The compiled reader takes an integer length, and -1 is what an explicit `null` means.
    if name == "stream_get_contents"
        && evaluated_args.len() >= 2
        && values.type_tag(evaluated_args[1])? == EVAL_TAG_NULL
    {
        let unlimited = values.int(-1)?;
        let mut arguments = evaluated_args.to_vec();
        arguments[1] = unlimited;
        let result = eval_host_stream_routine(name, &arguments, context, values);
        values.release(unlimited)?;
        return result;
    }
    eval_host_stream_routine(name, evaluated_args, context, values)
}

/// Calls the compiled routine registered for `name`, `None` when the program has none.
fn eval_host_stream_routine(
    name: &str,
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let entry = elephc_builtin_contract::eval_host_stream_entry_name(name);
    let Some(function) = context.native_function(&entry) else {
        return Ok(None);
    };
    let arguments = evaluated_args
        .iter()
        .map(|&value| EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value: value.borrowed(),
            ref_target: None,
        })
        .collect();
    let bound = bind_evaluated_native_function_args(&function, arguments, context, values)?;
    eval_native_function_with_values(function, bound, context, values).map(Some)
}

/// Reads up to `length - 1` bytes of one line, as `fgets($stream, $length)` does.
fn eval_host_stream_bounded_line(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let length = eval_int_value(evaluated_args[1], values)?;
    if length <= 0 {
        return eval_throw_builtin_value_error(
            "fgets(): Argument #2 ($length) must be greater than 0",
            context,
            values,
        );
    }
    let mut line = Vec::new();
    // The caller chooses the length, so the line counts against `memory_limit` while it grows.
    let mut charge = Charge::new(0).ok_or(EvalStatus::RuntimeFatal)?;
    while (line.len() as i64) < length - 1 && line.last() != Some(&b'\n') {
        let Some(byte) = eval_host_stream_routine("fgetc", &evaluated_args[..1], context, values)?
        else {
            return Ok(None);
        };
        let read = if values.type_tag(byte)? == EVAL_TAG_STRING {
            values.string_bytes(byte)?
        } else {
            Vec::new()
        };
        eval_release_value(context, values, byte)?;
        if read.is_empty() {
            break;
        }
        if !charge.grow(read.len()) {
            return Err(EvalStatus::RuntimeFatal);
        }
        line.extend(read);
    }
    if line.is_empty() && length > 1 {
        return values.bool_value(false).map(Some);
    }
    // The string built below is charged by the heap it lives in.
    drop(charge);
    values.string_bytes_value(&line).map(Some)
}

/// Reads one line of a transformed program stream through the compiled `fgets()`.
///
/// Returns `None` at the end of the stream, or when the program registered no reader.
pub(in crate::interpreter) fn eval_read_host_stream_line(
    stream: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(Vec<u8>, Charge)>, EvalStatus> {
    let read = eval_host_stream_routine("fgets", &[stream], context, values)?;
    eval_take_host_stream_string(read, context, values)
}

/// Reads a transformed program stream through the compiled `stream_get_contents()`.
///
/// `length` and `offset` are PHP's arguments, -1 meaning the whole rest and the current position.
pub(in crate::interpreter) fn eval_read_host_stream_contents(
    stream: RuntimeCellHandle,
    length: i64,
    offset: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(Vec<u8>, Charge)>, EvalStatus> {
    let length = values.int(length)?;
    let offset = match values.int(offset) {
        Ok(offset) => offset,
        Err(status) => {
            let _ = values.release(length);
            return Err(status);
        }
    };
    let read = eval_host_stream_routine("stream_get_contents", &[stream, length, offset], context, values);
    let released = values.release(length).and(values.release(offset));
    let read = eval_take_host_stream_string(read?, context, values);
    released?;
    read
}

/// Takes the bytes out of a compiled reader's result, releasing it.
///
/// The copy counts against `memory_limit` for as long as the caller keeps the returned charge.
fn eval_take_host_stream_string(
    result: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<(Vec<u8>, Charge)>, EvalStatus> {
    let Some(result) = result else {
        return Ok(None);
    };
    let bytes = values.type_tag(result).and_then(|tag| {
        if tag != EVAL_TAG_STRING {
            return Ok(None);
        }
        // Charged while the PHP string still exists, since both copies are live then.
        let bytes = values.string_bytes(result)?;
        let charge = Charge::new(bytes.len()).ok_or(EvalStatus::RuntimeFatal)?;
        Ok(Some((bytes, charge)))
    });
    let released = eval_release_value(context, values, result);
    let bytes = bytes?;
    released?;
    Ok(bytes)
}

/// Writes bytes to a transformed program stream through the compiled `fwrite()`.
///
/// Returns `None` when the program registered no writer, like an unknown stream.
pub(in crate::interpreter) fn eval_write_host_stream_bytes(
    payload: i64,
    data: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<Result<usize, i32>>, EvalStatus> {
    // An inert handle carries the descriptor without owning it, so releasing it closes nothing.
    let stream = values.hash_context(payload)?;
    let bytes = match values.string_bytes_value(data) {
        Ok(bytes) => bytes,
        Err(status) => {
            let _ = eval_release_value(context, values, stream);
            return Err(status);
        }
    };
    let written = eval_host_stream_routine("fwrite", &[stream, bytes], context, values);
    eval_release_value(context, values, bytes)?;
    eval_release_value(context, values, stream)?;
    let Some(written) = written? else {
        return Ok(None);
    };
    let count = if values.type_tag(written)? == EVAL_TAG_INT {
        Ok(eval_int_value(written, values)? as usize)
    } else {
        Err(libc::EIO)
    };
    eval_release_value(context, values, written)?;
    Ok(Some(count))
}
