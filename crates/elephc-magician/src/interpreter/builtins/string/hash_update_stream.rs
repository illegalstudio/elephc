//! Purpose:
//! Declarative eval registry entry for `hash_update_stream`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - A negative length reads to end of file; reading stops at the first empty read.
//! - A userspace-wrapper stream is read through its `stream_read()`, like `fread()`.
//! - A directory handle is an open stream whose read fails: nothing is fed.

eval_builtin! {
    contract: "hash_update_stream",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;

/// Bytes requested from the stream per step. php-src hashes 1024 bytes at a time, but out
/// of the stream's 8192-byte read buffer: that is the size a userspace wrapper's
/// `stream_read()` is asked for, and what the compiled prelude requests.
const CHUNK: usize = 8192;

/// Applies PHP `hash_update_stream($context, $stream, $length = -1)` and returns the
/// number of bytes fed into the context.
pub(in crate::interpreter) fn eval_hash_update_stream_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (hash_context, stream, length) = match evaluated_args {
        [hash_context, stream] => (*hash_context, *stream, -1),
        [hash_context, stream, length] => {
            (*hash_context, *stream, eval_int_value(*length, values)?)
        }
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    // php-src's order: the type of `$stream` is checked while parsing the arguments.
    // PHP 8.5 also resolves the stream there, so a resource that is not a stream is
    // reported before a finalized context; earlier versions fetch it after that check.
    if values.type_tag(stream)? != EVAL_TAG_RESOURCE {
        let given = eval_given_type_name(stream, context, values)?;
        return eval_throw_type_error(
            &format!(
                "hash_update_stream(): Argument #2 ($stream) must be of type resource, {given} given"
            ),
            context,
            values,
        );
    }
    // A closed handle is a resource that is no longer a stream; its payload cannot be
    // read as a table key (`eval_resource_payload` refuses the close sentinel).
    let stream = if eval_resource_is_closed(stream, context, values)? {
        None
    } else {
        Some(eval_resource_payload(stream, values)?)
    };
    let is_directory = stream.is_some_and(|id| context.resource_context(id).stream_resources().has_directory(id));
    let is_stream =
        is_directory || stream.is_some_and(|id| context.resource_context(id).stream_resources().has_stream(id));
    if !is_stream && crate::eval_php_profile::eval_php_version_id() >= 80_500 {
        return eval_throw_type_error(
            "hash_update_stream(): Argument #2 ($stream) must be an open stream resource",
            context,
            values,
        );
    }
    let id = super::hash_support::eval_hash_live_context(
        "hash_update_stream",
        hash_context,
        context,
        values,
    )?;
    let Some(stream) = stream.filter(|_| is_stream) else {
        return eval_throw_type_error(
            "hash_update_stream(): supplied resource is not a valid stream resource",
            context,
            values,
        );
    };
    if is_directory {
        return values.int(0);
    }
    let mut remaining = usize::try_from(length).ok();
    let mut consumed: i64 = 0;
    while remaining != Some(0) {
        let want = remaining.map_or(CHUNK, |left| left.min(CHUNK));
        let read = with_eval_resource_origin(stream, context, values, |origin, values| {
            match eval_user_wrapper_read_bytes(stream, want, origin, values)? {
                Some(bytes) => Ok(Some(bytes)),
                None => Ok(origin.stream_resources_mut().read(stream, want)),
            }
        })?;
        let Some(mut bytes) = read else {
            break;
        };
        // PHP drops what a wrapper returns past the requested count.
        bytes.truncate(want);
        if bytes.is_empty() {
            break;
        }
        context.resource_context_mut(id).stream_resources_mut().update_hash_context(id, &bytes);
        consumed += i64::try_from(bytes.len()).map_err(|_| EvalStatus::RuntimeFatal)?;
        remaining = remaining.map(|left| left - bytes.len());
    }
    values.int(consumed)
}
