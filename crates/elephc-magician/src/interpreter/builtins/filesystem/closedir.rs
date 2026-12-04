//! Purpose:
//! Declarative eval registry entry for `closedir`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here and delegated through the directory resource close helper.

eval_builtin! {
    contract: "closedir",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use super::*;
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};

/// Dispatches direct eval calls for the `closedir` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_closedir_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_unary_directory("closedir", args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `closedir` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_closedir_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_optional_directory_result("closedir", evaluated_args, context, values)
}

/// Evaluates PHP directory handle builtins over one eval expression.
pub(in crate::interpreter) fn eval_builtin_unary_directory(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let operands: Vec<_> = args.iter().collect();
    with_eval_operands(&operands, context, scope, values, |args, context, _, values| {
        eval_optional_directory_result(name, args, context, values)
    })
}

/// Resolves an explicit directory argument or roots the request's current default.
pub(super) fn eval_optional_directory_result(
    name: &str, args: &[RuntimeCellHandle], context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match args {
        [handle] if values.type_tag(*handle)? != EVAL_TAG_NULL => {
            return eval_unary_directory_result(name, *handle, context, values);
        }
        [] | [_] => {}
        _ => return Err(EvalStatus::RuntimeFatal),
    }
    if crate::eval_php_profile::eval_php_version_id() >= 80500 {
        values.warning(&format!(
            "Deprecated: {name}(): Passing null is deprecated, instead the last opened directory stream should be provided",
        ))?;
    }
    let Some(default) = context.stream_resources().directory_default() else {
        return eval_throw_type_error("No resource supplied", context, values);
    };
    let owner = RuntimeOwnerSlot::new(values.retain(default)?);
    with_runtime_owners(&owner, || {
        let result = eval_unary_directory_result(name, owner.borrowed(), context, values);
        finish_synthesized_method_arguments(result, [owner.take()], context, values)
    })
}

/// Evaluates a materialized directory handle builtin argument.
pub(in crate::interpreter) fn eval_unary_directory_result(
    name: &str,
    dir_handle: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let id = eval_directory_resource_id(dir_handle, values)?;
    match name {
        "closedir" => {
            if let Some(result) = eval_user_wrapper_closedir_result(id, dir_handle, context, values)? {
                return Ok(result);
            }
            if context.stream_resources_mut().close_directory(id) {
                values.resource_closed(dir_handle)?;
                forget_directory_default(dir_handle, context, values)?;
            }
            values.null()
        }
        "readdir" => {
            if let Some(result) = eval_user_wrapper_readdir_result(id, context, values)? {
                return Ok(result);
            }
            match context.stream_resources_mut().read_directory(id) {
                Some(name) => values.string(&name),
                None => values.bool_value(false),
            }
        }
        "rewinddir" => {
            if let Some(result) = eval_user_wrapper_rewinddir_result(id, context, values)? {
                return Ok(result);
            }
            context.stream_resources_mut().rewind_directory(id);
            values.null()
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Retires the request's default owner after explicit close has invalidated its cell.
pub(super) fn forget_directory_default(
    directory: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if let Some(owner) = context.stream_resources().take_directory_default(directory) {
        values.release(owner)?;
    }
    Ok(())
}

/// Converts a runtime resource cell into eval's zero-based directory id.
fn eval_directory_resource_id(
    dir_handle: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<i64, EvalStatus> {
    eval_resource_payload(dir_handle, values)
}
