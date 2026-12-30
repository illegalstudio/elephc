//! Purpose:
//! Declarative eval registry entry for `opendir`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here and delegated through the directory resource open helper.

eval_builtin! {
    contract: "opendir",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use super::super::collection_builder::with_collection_result;
use super::*;

/// Dispatches direct eval calls for the `opendir` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_opendir_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_opendir(args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `opendir` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_opendir_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [directory] => eval_opendir_result(*directory, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `opendir($directory)` over one eval expression.
pub(in crate::interpreter) fn eval_builtin_opendir(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [directory] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    with_eval_operands(&[directory], context, scope, values, |args, context, _, values| {
        eval_opendir_result(args[0], context, values)
    })
}

/// Opens a local directory and returns a resource cell or PHP false.
pub(in crate::interpreter) fn eval_opendir_result(
    directory: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let directory = eval_path_string(directory, values)?;
    let result = if let Some(result) = eval_user_wrapper_opendir_result(&directory, context, values)? {
        result
    } else if let Some(id) = context.stream_resources_mut().open_directory(&directory) {
        match values.resource(id) {
            Ok(result) => result,
            Err(error) => {
                context.stream_resources_mut().close_directory(id);
                return Err(error);
            }
        }
    } else {
        return values.bool_value(false);
    };
    with_collection_result(values, |values, result_owner| {
        result_owner.publish(result);
        if values.type_tag(result_owner.borrowed())? == EVAL_TAG_RESOURCE {
            let owner = values.retain(result_owner.borrowed())?;
            if let Some(previous) = context.stream_resources().set_directory_default(owner) {
                values.release(previous)?;
            }
        }
        Ok(())
    })
}
