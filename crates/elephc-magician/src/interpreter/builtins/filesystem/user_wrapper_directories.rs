//! Purpose:
//! Dispatches eval directory builtins to userspace stream-wrapper directory methods.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem::opendir` and `closedir`
//!   builtin owners for directory-resource operations.
//!
//! Key details:
//! - `dir_opendir()` owns the wrapper object for the directory resource lifetime;
//!   `dir_closedir()` releases it, while `readdir()`/`rewinddir()` reuse it.

use super::super::super::*;
use super::super::collection_builder::{with_collection_cells, with_collection_result};
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};
use super::user_wrapper_streams::eval_user_wrapper_method;

/// Dispatches `opendir($path)` to a wrapper object's `dir_opendir()` method.
pub(in crate::interpreter) fn eval_user_wrapper_opendir_result(
    path: &str,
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
    let Some((declaring_class, dir_opendir)) =
        eval_user_wrapper_method(class.name(), "dir_opendir", context)
    else {
        return values.bool_value(false).map(Some);
    };
    let mut scope = ElephcEvalScope::new();
    let object = RuntimeOwnerSlot::new(eval_dynamic_class_new_object(
        &class, Vec::new(), context, &mut scope, values,
    )?);
    with_runtime_owners(&object, || {
        let opened = (|| {
            let args = with_collection_cells(values, |values, owners| {
                let path = owners.stage(values.string(path)?);
                let options = owners.stage(values.int(0)?);
                let _ = owners.take_all().transfer();
                Ok(positional_args(vec![path, options]))
            })?;
            let result = eval_dynamic_method_with_owned_values(
                &declaring_class, class.name(), &dir_opendir, object.borrowed(),
                args, context, values,
            )?;
            with_collection_cells(values, |values, owners| {
                let result = owners.stage(result);
                values.truthy(result.borrowed())
            })
        })();
        if matches!(opened, Ok(true)) {
            let id = context.stream_resources_mut().open_user_wrapper_directory(
                object.take(), class.name(),
            );
            return match values.resource(id) {
                Ok(resource) => Ok(Some(resource)),
                Err(status) => {
                    if let Some(info) = context.stream_resources_mut().close_user_wrapper_directory(id) {
                        values.release(info.object)?;
                    }
                    Err(status)
                }
            };
        }
        let released = values.release(object.take());
        opened.and(released)?;
        values.bool_value(false).map(Some)
    })
}

/// Detaches the directory and marks its resource closed before invoking `dir_closedir()`.
pub(in crate::interpreter) fn eval_user_wrapper_closedir_result(
    id: i64,
    handle: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(info) = context.stream_resources_mut().close_user_wrapper_directory(id) else {
        return Ok(None);
    };
    let object = RuntimeOwnerSlot::new(info.object);
    with_runtime_owners(&object, || {
        let closed = (|| {
            values.resource_closed(handle)?;
            if let Some((declaring_class, dir_closedir)) =
                eval_user_wrapper_method(&info.class_name, "dir_closedir", context)
            {
                let result = eval_dynamic_method_with_owned_values(
                    &declaring_class, &info.class_name, &dir_closedir, object.borrowed(),
                    Vec::new(), context, values,
                )?;
                values.release(result)?;
            }
            Ok(())
        })();
        let released = values.release(object.take());
        closed.and(released)?;
        values.null().map(Some)
    })
}

/// Dispatches `readdir($handle)` to a wrapper object's `dir_readdir()` method.
pub(in crate::interpreter) fn eval_user_wrapper_readdir_result(
    id: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(info) = context.stream_resources().user_wrapper_directory_info(id) else {
        return Ok(None);
    };
    let Some((declaring_class, dir_readdir)) =
        eval_user_wrapper_method(&info.class_name, "dir_readdir", context)
    else {
        return values.bool_value(false).map(Some);
    };
    with_collection_result(values, |values, result| {
        let value = eval_dynamic_method_with_owned_values(
            &declaring_class,
            &info.class_name,
            &dir_readdir,
            info.object,
            Vec::new(),
            context,
            values,
        )?;
        result.publish(value);
        if values.type_tag(result.borrowed())? == EVAL_TAG_STRING
            && values.string_bytes(result.borrowed())?.is_empty()
        {
            let empty = values.bool_value(false)?;
            let previous = result
                .replace(Some(empty))
                .expect("the directory result owner must still be published");
            values.release(previous)?;
        }
        Ok(())
    })
    .map(Some)
}

/// Dispatches `rewinddir($handle)` to a wrapper object's `dir_rewinddir()` method.
pub(in crate::interpreter) fn eval_user_wrapper_rewinddir_result(
    id: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(info) = context.stream_resources().user_wrapper_directory_info(id) else {
        return Ok(None);
    };
    if let Some((declaring_class, dir_rewinddir)) =
        eval_user_wrapper_method(&info.class_name, "dir_rewinddir", context)
    {
        let result = eval_dynamic_method_with_owned_values(
            &declaring_class,
            &info.class_name,
            &dir_rewinddir,
            info.object,
            Vec::new(),
            context,
            values,
        )?;
        values.release(result)?;
    }
    values.null().map(Some)
}
