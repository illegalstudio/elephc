//! Purpose:
//! Dispatches path mutation builtins to eval userspace stream wrappers.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem::unlink`, `copy`, and `chdir`
//!   builtin owners when the source path scheme is registered.
//!
//! Key details:
//! - Path methods use a throwaway wrapper instance, matching the generated
//!   runtime's path-op helpers instead of reusing open stream resources.

use super::super::super::*;
use super::user_wrapper_streams::{eval_user_wrapper_method, with_temporary_user_wrapper};
use crate::runtime_hooks::owner_frames::StagedRuntimeOwners;

/// Dispatches `unlink($path)` to a wrapper object's `unlink()` method.
pub(in crate::interpreter) fn eval_user_wrapper_unlink_result(
    path: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    eval_user_wrapper_path_method_result(path, "unlink", context, values, |_, _| Ok(Vec::new()))
}

/// Dispatches `mkdir($path)` or `rmdir($path)` to the registered wrapper.
pub(in crate::interpreter) fn eval_user_wrapper_single_path_op_result(
    name: &str,
    path: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    match name {
        "mkdir" => eval_user_wrapper_mkdir_result(path, DEFAULT_MKDIR_PERMISSIONS, false, context, values),
        "rmdir" => eval_user_wrapper_path_method_result(path, name, context, values, |values, owners| {
            Ok(vec![owners.stage(values.int(0)?)])
        }),
        _ => Ok(None),
    }
}

/// PHP's default `mkdir()` `$permissions`, which the wrapper receives verbatim.
pub(in crate::interpreter) const DEFAULT_MKDIR_PERMISSIONS: i64 = 0o777;

/// PHP's `STREAM_MKDIR_RECURSIVE`, set when `$recursive` is requested.
const STREAM_MKDIR_RECURSIVE: i64 = 1;

/// PHP's `STREAM_REPORT_ERRORS`, which `mkdir()` sets unconditionally.
///
/// Measured on PHP 8.5.10 with a userland wrapper: `mkdir("w://d")` calls
/// `mkdir($path, 511, 8)` and `mkdir("w://d", 0700, true)` calls `mkdir($path, 448, 9)`.
const STREAM_REPORT_ERRORS: i64 = 8;

/// Dispatches `mkdir($path, $permissions, $recursive)` to a registered wrapper.
///
/// A wrapper's `mkdir` method takes `($path, $mode, $options)`, and both trailing arguments
/// used to be hard-coded to `0` — so a wrapper saw neither the requested permissions, nor
/// that recursive creation was asked for, nor the report-errors bit PHP always sets
/// (issue #506).
pub(in crate::interpreter) fn eval_user_wrapper_mkdir_result(
    path: &str,
    permissions: i64,
    recursive: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let options = STREAM_REPORT_ERRORS | if recursive { STREAM_MKDIR_RECURSIVE } else { 0 };
    eval_user_wrapper_path_method_result(path, "mkdir", context, values, |values, owners| {
        let permissions = owners.stage(values.int(permissions)?);
        let options = owners.stage(values.int(options)?);
        Ok(vec![permissions, options])
    })
}

/// Dispatches `rename($from, $to)` using the source path's wrapper scheme.
pub(in crate::interpreter) fn eval_user_wrapper_rename_result(
    from: &str,
    to: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    eval_user_wrapper_path_method_result(from, "rename", context, values, |values, owners| {
        Ok(vec![owners.stage(values.string(to)?)])
    })
}

/// Instantiates the wrapper for one path and invokes a boolean path method.
fn eval_user_wrapper_path_method_result<V>(
    path: &str,
    method_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut V,
    extra_args: impl FnOnce(&mut V, &StagedRuntimeOwners) -> Result<Vec<RuntimeCellHandle>, EvalStatus>,
) -> Result<Option<RuntimeCellHandle>, EvalStatus>
where
    V: RuntimeValueOps,
{
    let Some(class_name) = context
        .stream_resources()
        .user_stream_wrapper_class_for_path(path)
    else {
        return Ok(None);
    };
    let Some(class) = context.class(&class_name).cloned() else {
        return values.bool_value(false).map(Some);
    };
    let Some((declaring_class, method)) =
        eval_user_wrapper_method(class.name(), method_name, context)
    else {
        return values.bool_value(false).map(Some);
    };
    let result = with_temporary_user_wrapper(&class, context, values, |object, context, values| {
        eval_dynamic_method_with_staged_values(
            &declaring_class, class.name(), &method, object, context, values,
            |values, owners| {
                let path = owners.stage(values.string(path)?);
                let mut args = vec![path];
                args.extend(extra_args(values, owners)?);
                Ok(positional_args(args))
            },
        )
    })?;
    let ok = consume_eval_truthiness(result, values)?;
    values.bool_value(ok).map(Some)
}
