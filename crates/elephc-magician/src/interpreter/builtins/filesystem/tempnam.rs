//! Purpose:
//! Declarative eval registry entry for `tempnam`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Runtime dispatch is declared here and delegated through the temporary-name helper.

eval_builtin! {
    contract: "tempnam",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use std::ffi::OsStr;
use std::os::unix::{ffi::OsStrExt, fs::OpenOptionsExt};
use std::path::{Path, PathBuf};

/// Dispatches direct eval calls for the `tempnam` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_tempnam_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_tempnam(args, context, scope, values)
}

/// Dispatches evaluated-argument calls for the `tempnam` filesystem builtin through the area dispatcher.
pub(in crate::interpreter) fn eval_tempnam_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [directory, prefix] => eval_tempnam_result(*directory, *prefix, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates PHP `tempnam($directory, $prefix)` over eval expressions.
pub(in crate::interpreter) fn eval_builtin_tempnam(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [directory, prefix] = args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let directory = eval_expr(directory, context, scope, values)?;
    let prefix = eval_expr(prefix, context, scope, values)?;
    eval_tempnam_result(directory, prefix, context, values)
}

/// Creates a unique local temporary file and returns its path, or an empty string on failure.
pub(in crate::interpreter) fn eval_tempnam_result(
    directory: RuntimeCellHandle,
    prefix: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let directory = values.string_bytes(directory)?;
    if directory.contains(&0) {
        return eval_throw_builtin_value_error(
            "tempnam(): Argument #1 ($directory) must not contain any null bytes",
            context,
            values,
        );
    }
    let prefix = values.string_bytes(prefix)?;
    if prefix.contains(&0) {
        return eval_throw_builtin_value_error(
            "tempnam(): Argument #2 ($prefix) must not contain any null bytes",
            context,
            values,
        );
    }
    let basename = prefix
        .rsplit(|byte| *byte == b'/')
        .find(|component| !component.is_empty())
        .unwrap_or_default();
    let prefix = &basename[..basename.len().min(63)];
    if !directory.is_empty() {
        let directory = Path::new(OsStr::from_bytes(&directory));
        if let Some(path) = create_tempnam_file(directory, prefix) {
            return values.string_bytes_value(path.as_os_str().as_bytes());
        }
        values.warning("Notice: tempnam(): file created in the system's temporary directory")?;
    }
    match create_tempnam_file(Path::new("/tmp"), prefix) {
        Some(path) => values.string_bytes_value(path.as_os_str().as_bytes()),
        None => values.string(""),
    }
}

/// Resolves a directory and creates a private file there without overwriting existing files.
fn create_tempnam_file(directory: &Path, prefix: &[u8]) -> Option<PathBuf> {
    let directory = directory.canonicalize().ok()?;
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    for attempt in 0..1000_u32 {
        let mut filename = prefix.to_vec();
        filename.extend_from_slice(format!("{}_{nonce:x}_{attempt}", std::process::id()).as_bytes());
        let candidate = directory.join(OsStr::from_bytes(&filename));
        match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&candidate)
        {
            Ok(_) => return Some(candidate),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}
