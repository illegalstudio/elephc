//! Purpose:
//! Dispatches eval userspace stream wrapper resources into wrapper class methods.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem::streams` for `fopen()`,
//!   `fread()`, `fwrite()`, `feof()`, and `fclose()`.
//!
//! Key details:
//! - Registered wrapper resources keep the wrapper object in eval-local resource
//!   state; file-backed streams continue to use the normal host-file path.
//! - `stream_open()` receives a synthetic by-ref `opened_path` cell. Magician
//!   accepts writes to it, but currently keeps the original URL as the stream URI.

use super::super::super::*;
use super::super::collection_builder::with_collection_cells;
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, StagedRuntimeOwners, with_runtime_owners};

/// Separates wrapper selection from the public allocation of a resource cell.
pub(super) enum UserWrapperOpen {
    NoMatch,
    Rejected,
    Open(i64),
}

/// Chooses which PHP callbacks and resource updates accompany stream retirement.
#[derive(Clone, Copy)]
pub(super) enum UserWrapperRetirement {
    Discard,
    Close,
    ExplicitClose(RuntimeCellHandle),
}

/// Opens a registered eval userspace stream wrapper, or reports no match.
pub(in crate::interpreter) fn eval_user_wrapper_fopen_result(
    filename: &str,
    mode: &str,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    match eval_open_user_wrapper_stream(filename, mode, context, scope, values)? {
        UserWrapperOpen::NoMatch => Ok(None),
        UserWrapperOpen::Rejected => values.bool_value(false).map(Some),
        UserWrapperOpen::Open(id) => match values.resource(id) {
            Ok(resource) => Ok(Some(resource)),
            Err(status) => {
                eval_retire_user_wrapper_stream(id, UserWrapperRetirement::Discard, context, values)?;
                Err(status)
            }
        },
    }
}

/// Handles the last native cell owner of an eval-owned stream, directory or stream context.
#[cfg(not(test))]
pub(crate) fn retire_eval_resource(
    id: i64, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let options = context.stream_resources_mut().retire_resource_metadata(id);
    if let Some(options) = options {
        return values.release(options);
    }
    if !eval_retire_user_wrapper_stream(id, UserWrapperRetirement::Close, context, values)?
        && !super::user_wrapper_directories::eval_retire_user_wrapper_directory(id, None, context, values)?
        && !context.stream_resources_mut().close_directory(id)
    {
        context.stream_resources_mut().close(id);
    }
    Ok(())
}

/// Runs wrapper open and publishes the receiver in the registry once accepted.
pub(super) fn eval_open_user_wrapper_stream(
    filename: &str,
    mode: &str,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<UserWrapperOpen, EvalStatus> {
    let Some(class_name) = context
        .stream_resources()
        .user_stream_wrapper_class_for_path(filename)
    else {
        return Ok(UserWrapperOpen::NoMatch);
    };
    let Some(class) = context.class(&class_name).cloned() else {
        return Ok(UserWrapperOpen::Rejected);
    };
    let Some((declaring_class, stream_open)) =
        eval_user_wrapper_method(class.name(), "stream_open", context)
    else {
        return Ok(UserWrapperOpen::Rejected);
    };
    let object = RuntimeOwnerSlot::new(eval_dynamic_class_new_object(
        &class, Vec::new(), context, scope, values,
    )?);
    with_runtime_owners(&object, || {
        let opened = (|| {
            let result = eval_dynamic_method_with_staged_values(
                &declaring_class, class.name(), &stream_open, object.borrowed(), context, values,
                |values, owners| eval_user_wrapper_stream_open_args(filename, mode, values, owners),
            )?;
            consume_eval_truthiness(result, values)
        })();
        if matches!(opened, Ok(true)) {
            let id = context.stream_resources_mut().open_user_wrapper_stream(
                object.take(), class.name(), filename, mode,
            );
            Ok(UserWrapperOpen::Open(id))
        } else {
            let released = values.release(object.take());
            opened.and(released).map(|()| UserWrapperOpen::Rejected)
        }
    })
}

/// Detaches the wrapper before callbacks can reenter and retires its receiver on every outcome.
pub(super) fn eval_retire_user_wrapper_stream(
    id: i64,
    retirement: UserWrapperRetirement,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some(info) = context.stream_resources_mut().close_user_wrapper_stream(id) else {
        return Ok(false);
    };
    let object = RuntimeOwnerSlot::new(info.object);
    with_runtime_owners(&object, || {
        let operation = (|| {
            if let UserWrapperRetirement::ExplicitClose(stream) = retirement {
                values.resource_closed(stream)?;
            }
            let method = match retirement {
                UserWrapperRetirement::Discard => None,
                _ => eval_user_wrapper_method(&info.class_name, "stream_close", context),
            };
            if let Some((declaring_class, stream_close)) = method {
                let result = eval_dynamic_method_with_owned_values(
                    &declaring_class, &info.class_name, &stream_close, object.borrowed(),
                    Vec::new(), context, values,
                )?;
                values.release(result)?;
            }
            Ok(())
        })();
        let released = values.release(object.take());
        operation.and(released).map(|()| true)
    })
}

/// Dispatches `fread()` or `fgetc()` to a wrapper object's `stream_read()`.
pub(in crate::interpreter) fn eval_user_wrapper_fread_result(
    id: i64,
    length: usize,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(bytes) = eval_user_wrapper_read_bytes(id, length, context, values)? else {
        return Ok(None);
    };
    values.string_bytes_value(&bytes).map(Some)
}

/// Dispatches `fwrite()` to a wrapper object's `stream_write()`.
pub(in crate::interpreter) fn eval_user_wrapper_fwrite_result(
    id: i64,
    data: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(written) = eval_user_wrapper_write_bytes(id, data, context, values)? else {
        return Ok(None);
    };
    values.int(written).map(Some)
}

/// Dispatches `feof()` to a wrapper object's `stream_eof()`.
pub(in crate::interpreter) fn eval_user_wrapper_feof_result(
    id: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if context.stream_resources().user_wrapper_stream_info(id).is_none() {
        return Ok(None);
    }
    let eof = eval_user_wrapper_eof_bool(id, context, values)?;
    values.bool_value(eof).map(Some)
}

/// Dispatches `fseek()` or `rewind()` to a wrapper object's `stream_seek()`.
pub(in crate::interpreter) fn eval_user_wrapper_fseek_result(
    id: i64,
    offset: i64,
    whence: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<bool>, EvalStatus> {
    if context.stream_resources().user_wrapper_stream_info(id).is_none() {
        return Ok(None);
    }
    eval_user_wrapper_seek_bool(id, offset, whence, context, values).map(Some)
}

/// Reads the remaining or bounded contents from a userspace-wrapper stream.
pub(in crate::interpreter) fn eval_user_wrapper_stream_get_contents_result(
    id: i64,
    length: Option<usize>,
    offset: Option<i64>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if context.stream_resources().user_wrapper_stream_info(id).is_none() {
        return Ok(None);
    }
    let Some(bytes) =
        eval_user_wrapper_contents_bytes(id, length, offset, context, values)?
    else {
        return values.bool_value(false).map(Some);
    };
    values.string_bytes_value(&bytes).map(Some)
}

/// Copies between independent resource owners, dispatching wrapper methods where needed.
pub(super) fn eval_stream_copy_between_origins(
    from: i64,
    to: i64,
    length: Option<usize>,
    offset: Option<i64>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let bytes = with_eval_resource_origin(from, context, values, |context, values| {
        if context.stream_resources().user_wrapper_stream_info(from).is_some() {
            eval_user_wrapper_contents_bytes(from, length, offset, context, values)
        } else {
            Ok(context.stream_resources_mut().get_contents(from, length, offset))
        }
    })?;
    let Some(bytes) = bytes else {
        return values.bool_value(false);
    };
    with_eval_resource_origin(to, context, values, |context, values| {
        let written = if context.stream_resources().user_wrapper_stream_info(to).is_some() {
            eval_user_wrapper_write_bytes(to, &bytes, context, values)?
        } else {
            context.stream_resources_mut().write(to, &bytes)
                .map(i64::try_from).transpose().map_err(|_| EvalStatus::RuntimeFatal)?
        };
        match written {
            Some(size) => values.int(size),
            None => values.bool_value(false),
        }
    })
}

/// Streams remaining wrapper bytes to eval output and returns the byte count.
pub(in crate::interpreter) fn eval_user_wrapper_fpassthru_result(
    id: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if context.stream_resources().user_wrapper_stream_info(id).is_none() {
        return Ok(None);
    }
    let Some(bytes) = eval_user_wrapper_contents_bytes(id, None, None, context, values)? else {
        return values.bool_value(false).map(Some);
    };
    let len = i64::try_from(bytes.len()).map_err(|_| EvalStatus::RuntimeFatal)?;
    values.echo_bytes(&bytes)?;
    values.int(len).map(Some)
}

/// Dispatches path-based filesystem probes to a wrapper object's `url_stat()`.
pub(in crate::interpreter) fn eval_user_wrapper_url_stat_result(
    path: &str,
    flags: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(class_name) = context
        .stream_resources()
        .user_stream_wrapper_class_for_path(path)
    else {
        return Ok(None);
    };
    let Some(class) = context.class(&class_name).cloned() else {
        return values.bool_value(false).map(Some);
    };
    let Some((declaring_class, url_stat)) =
        eval_user_wrapper_method(class.name(), "url_stat", context)
    else {
        return values.bool_value(false).map(Some);
    };
    let result = with_temporary_user_wrapper(&class, context, values, |object, context, values| {
        eval_dynamic_method_with_staged_values(
            &declaring_class, class.name(), &url_stat, object, context, values,
            |values, owners| {
                let path = owners.stage(values.string(path)?);
                let flags = owners.stage(values.int(flags)?);
                Ok(positional_args(vec![path, flags]))
            },
        )
    })?;
    Ok(Some(result))
}

/// Keeps the descriptor open while an eval wrapper performs a protected callback.
fn with_wrapper_operation<T>(
    context: &mut ElephcEvalContext, id: i64,
    callback: impl FnOnce(&mut ElephcEvalContext) -> Result<T, EvalStatus>,
) -> Result<T, EvalStatus> {
    if !context.stream_resources_mut().begin_wrapper_operation(id) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let result = callback(context);
    context.stream_resources_mut().end_wrapper_operation(id);
    result
}

/// Reads one chunk from a userspace-wrapper stream.
pub(in crate::interpreter) fn eval_user_wrapper_read_bytes(
    id: i64,
    length: usize,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<Vec<u8>>, EvalStatus> {
    let Some(info) = context.stream_resources().user_wrapper_stream_info(id) else {
        return Ok(None);
    };
    let Some((declaring_class, stream_read)) =
        eval_user_wrapper_method(&info.class_name, "stream_read", context)
    else {
        return Ok(None);
    };
    let result = with_wrapper_operation(context, id, |context| {
        let length = values.int(i64::try_from(length).map_err(|_| EvalStatus::RuntimeFatal)?)?;
        eval_dynamic_method_with_owned_values(
            &declaring_class, &info.class_name, &stream_read, info.object,
            positional_args(vec![length]), context, values,
        )
    })?;
    let bytes = with_collection_cells(values, |values, owners| {
        let result = owners.stage(result);
        values.string_bytes(result.borrowed())
    })?;
    context
        .stream_resources_mut()
        .set_user_wrapper_eof(id, bytes.is_empty());
    Ok(Some(bytes))
}

/// Writes one byte slice to a userspace-wrapper stream.
fn eval_user_wrapper_write_bytes(
    id: i64,
    data: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<i64>, EvalStatus> {
    let Some(info) = context.stream_resources().user_wrapper_stream_info(id) else {
        return Ok(None);
    };
    let Some((declaring_class, stream_write)) =
        eval_user_wrapper_method(&info.class_name, "stream_write", context)
    else {
        return Ok(None);
    };
    let result = with_wrapper_operation(context, id, |context| {
        let data = values.string_bytes_value(data)?;
        eval_dynamic_method_with_owned_values(
            &declaring_class, &info.class_name, &stream_write, info.object,
            positional_args(vec![data]), context, values,
        )
    })?;
    let written = with_collection_cells(values, |values, owners| {
        let result = owners.stage(result);
        eval_int_value(result.borrowed(), values)
    })?;
    context.stream_resources_mut().set_user_wrapper_eof(id, false);
    Ok(Some(written))
}

/// Reads wrapper bytes until EOF or a finite length cap.
fn eval_user_wrapper_contents_bytes(
    id: i64,
    length: Option<usize>,
    offset: Option<i64>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<Vec<u8>>, EvalStatus> {
    if let Some(offset) = offset {
        if !eval_user_wrapper_seek_bool(id, offset, 0, context, values)? {
            return Ok(None);
        }
    }
    let mut bytes = Vec::new();
    loop {
        if length.is_some_and(|limit| bytes.len() >= limit) {
            break;
        }
        if eval_user_wrapper_eof_bool(id, context, values)? {
            break;
        }
        let remaining = length
            .map(|limit| limit.saturating_sub(bytes.len()))
            .unwrap_or(8192);
        let Some(mut chunk) =
            eval_user_wrapper_read_bytes(id, remaining, context, values)?
        else {
            return Ok(None);
        };
        if chunk.is_empty() {
            break;
        }
        if let Some(limit) = length {
            chunk.truncate(limit.saturating_sub(bytes.len()));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(Some(bytes))
}

/// Returns a userspace-wrapper EOF result, falling back to cached EOF state.
pub(in crate::interpreter) fn eval_user_wrapper_eof_bool(
    id: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some(info) = context.stream_resources().user_wrapper_stream_info(id) else {
        return Ok(false);
    };
    let Some((declaring_class, stream_eof)) =
        eval_user_wrapper_method(&info.class_name, "stream_eof", context)
    else {
        return Ok(info.eof);
    };
    let result = eval_dynamic_method_with_owned_values(
        &declaring_class,
        &info.class_name,
        &stream_eof,
        info.object,
        Vec::new(),
        context,
        values,
    )?;
    let eof = with_collection_cells(values, |values, owners| {
        let result = owners.stage(result);
        values.truthy(result.borrowed())
    })?;
    context.stream_resources_mut().set_user_wrapper_eof(id, eof);
    Ok(eof)
}

/// Returns a userspace-wrapper seek result, or false when the method is absent.
fn eval_user_wrapper_seek_bool(
    id: i64,
    offset: i64,
    whence: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some(info) = context.stream_resources().user_wrapper_stream_info(id) else {
        return Ok(false);
    };
    let Some((declaring_class, stream_seek)) =
        eval_user_wrapper_method(&info.class_name, "stream_seek", context)
    else {
        return Ok(false);
    };
    let result = with_wrapper_operation(context, id, |context| {
        eval_dynamic_method_with_staged_values(
            &declaring_class, &info.class_name, &stream_seek, info.object, context, values,
            |values, owners| {
                let offset = owners.stage(values.int(offset)?);
                let whence = owners.stage(values.int(whence)?);
                Ok(positional_args(vec![offset, whence]))
            },
        )
    })?;
    let ok = with_collection_cells(values, |values, owners| {
        let result = owners.stage(result);
        values.truthy(result.borrowed())
    })?;
    if ok {
        context.stream_resources_mut().set_user_wrapper_eof(id, false);
    }
    Ok(ok)
}

/// Builds the four PHP arguments passed to a wrapper `stream_open()` method.
fn eval_user_wrapper_stream_open_args(
    filename: &str,
    mode: &str,
    values: &mut impl RuntimeValueOps,
    owners: &StagedRuntimeOwners,
) -> Result<Vec<EvaluatedCallArg>, EvalStatus> {
    let path = owners.stage(values.string(filename)?);
    let mode = owners.stage(values.string(mode)?);
    let options = owners.stage(values.int(0)?);
    let opened_path = owners.stage(values.null()?);
    Ok(vec![
        EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value: path,
            ref_target: None,
        },
        EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value: mode,
            ref_target: None,
        },
        EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value: options,
            ref_target: None,
        },
        EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value: opened_path,
            ref_target: Some(EvalReferenceTarget::Cell { cell: opened_path }),
        },
    ])
}

/// Keeps a throwaway wrapper instance live through its callback and retires it before transferring the result.
pub(super) fn with_temporary_user_wrapper<V: RuntimeValueOps>(
    class: &EvalClass, context: &mut ElephcEvalContext, values: &mut V,
    invoke: impl FnOnce(
        RuntimeCellHandle, &mut ElephcEvalContext, &mut V,
    ) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let object = RuntimeOwnerSlot::new(eval_dynamic_class_new_object(
        class, Vec::new(), context, &mut ElephcEvalScope::new(), values,
    )?);
    with_runtime_owners(&object, || {
        let result = invoke(object.borrowed(), context, values);
        finish_synthesized_method_arguments(result, [object.take()], context, values)
    })
}

/// Returns a callable eval-declared wrapper method.
pub(in crate::interpreter) fn eval_user_wrapper_method(
    class_name: &str,
    method_name: &str,
    context: &ElephcEvalContext,
) -> Option<(String, EvalClassMethod)> {
    let (declaring_class, method) = context.class_method(class_name, method_name)?;
    if method.visibility() != EvalVisibility::Public || method.is_static() || method.is_abstract() {
        return None;
    }
    Some((declaring_class, method))
}
