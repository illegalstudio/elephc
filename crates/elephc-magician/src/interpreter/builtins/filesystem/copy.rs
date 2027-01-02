//! Purpose:
//! Declarative eval registry entry for `copy`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here and delegated through the binary path operation helper.
//! - `copy()` follows php-src's `php_copy_file_ctx()`: the destination is opened, which empties it,
//!   only once the source is open, and a file is never copied onto itself. `std::fs::copy()` empties
//!   such a file, and also copies the permissions, which php does not.

eval_builtin! {
    contract: "copy",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use crate::stream_wrappers;
use super::*;
use std::io::Error;
use std::os::unix::fs::{MetadataExt, OpenOptionsExt};

/// Dispatches direct eval calls for the `copy` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_copy_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_binary_path_bool("copy", args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `copy` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_copy_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [from, to] => eval_binary_path_bool_result("copy", *from, *to, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates a two-path filesystem operation that returns a PHP boolean.
pub(in crate::interpreter) fn eval_builtin_binary_path_bool(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [from, to] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let from = eval_expr(from, context, scope, values)?;
    let to = eval_expr(to, context, scope, values)?;
    eval_binary_path_bool_result(name, from, to, context, values)
}

/// Executes a two-path filesystem operation and returns whether it succeeded.
pub(in crate::interpreter) fn eval_binary_path_bool_result(
    name: &str,
    from: RuntimeCellHandle,
    to: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let from = eval_path_string(from, values)?;
    let to = eval_path_string(to, values)?;
    if name == "copy" {
        return eval_copy_result(&from, &to, context, values);
    }
    if name == "rename" {
        if let Some(result) = eval_user_wrapper_rename_result(&from, &to, context, values)? {
            return Ok(result);
        }
    }
    let Some(from) = stream_wrappers::local_filesystem_path(&from) else {
        return values.bool_value(false);
    };
    let Some(to) = stream_wrappers::local_filesystem_path(&to) else {
        return values.bool_value(false);
    };
    let ok = match name {
        "link" => std::fs::hard_link(from, to).is_ok(),
        "rename" => std::fs::rename(from, to).is_ok(),
        "symlink" => std::os::unix::fs::symlink(from, to).is_ok(),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    values.bool_value(ok)
}

/// Copies one local file, with php's warnings, and returns whether the whole file was copied.
fn eval_copy_result(
    from: &str,
    to: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if from.is_empty() {
        return eval_throw_builtin_value_error("Path must not be empty", context, values);
    }
    let (Some(source), Some(target)) =
        (stream_wrappers::local_filesystem_path(from), stream_wrappers::local_filesystem_path(to))
    else {
        return values.bool_value(false);
    };
    if let Ok(source) = std::fs::metadata(&source) {
        if source.is_dir() {
            values.warning("copy(): The first argument to copy() function cannot be a directory")?;
            return values.bool_value(false);
        }
        if let Ok(target) = std::fs::metadata(&target) {
            if target.is_dir() {
                values.warning("copy(): The second argument to copy() function cannot be a directory")?;
                return values.bool_value(false);
            }
            if (source.dev(), source.ino()) == (target.dev(), target.ino()) {
                return values.bool_value(false);
            }
        }
    }
    let mut source = match std::fs::File::open(&source) {
        Ok(file) => file,
        Err(error) => return eval_copy_not_opened(from, &error, values),
    };
    if to.is_empty() {
        return eval_throw_builtin_value_error("Path must not be empty", context, values);
    }
    let mut options = std::fs::OpenOptions::new();
    let mut target = match options.write(true).create(true).truncate(true).mode(0o666).open(&target) {
        Ok(file) => file,
        Err(error) => {
            // A warning handler that throws unwinds past this frame without running its drops.
            drop(source);
            return eval_copy_not_opened(to, &error, values);
        }
    };
    let copied = std::io::copy(&mut source, &mut target).is_ok();
    values.bool_value(copied)
}

/// Raises php's warning for a path that did not open, and answers `false`. The path is left out
/// from PHP 8.6.
fn eval_copy_not_opened(
    path: &str,
    error: &Error,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let errno = error.raw_os_error().unwrap_or(0);
    let reason = unsafe { std::ffi::CStr::from_ptr(libc::strerror(errno)) }.to_string_lossy();
    let named = if crate::eval_php_profile::eval_php_version_id() < 80_600 { path } else { "" };
    values.warning(&format!("copy({named}): Failed to open stream: {reason}"))?;
    values.bool_value(false)
}
