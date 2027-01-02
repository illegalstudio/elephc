//! Purpose:
//! Declarative eval registry entry for `scandir`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - The names are sorted by `strcoll()`, as php-src's `php_stream_scandir()` does.
//! - User wrappers registered for the path's scheme list their own entries.

eval_builtin! {
    contract: "scandir",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;
use super::user_wrapper_directories::*;
use std::os::unix::ffi::{OsStrExt, OsStringExt};

/// `SCANDIR_SORT_ASCENDING`.
const SORT_ASCENDING: i64 = 0;
/// `SCANDIR_SORT_NONE`. Any other value sorts in descending order.
const SORT_NONE: i64 = 2;

/// Evaluates a direct call's arguments in source order and lists the directory.
pub(in crate::interpreter) fn eval_scandir_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let args = args
        .iter()
        .map(|arg| eval_expr(arg, context, scope, values))
        .collect::<Result<Vec<_>, _>>()?;
    eval_scandir_declared_values_result(&args, context, values)
}

/// Lists a directory from evaluated arguments: `$directory`, `$sorting_order` and `$context`.
///
/// The checks run in php-src's order: the three arguments bind left to right, then the empty path
/// and a resource that is no stream context are refused. A directory that does not open answers
/// `false` after php's two warnings.
pub(in crate::interpreter) fn eval_scandir_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (directory, order, stream_context) = match evaluated_args {
        [directory] => (*directory, None, None),
        [directory, order] => (*directory, Some(*order), None),
        [directory, order, stream_context] => (*directory, Some(*order), Some(*stream_context)),
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let directory = eval_string_param(directory, "scandir", 1, "directory", context, values)?;
    if directory.contains(&0) {
        let message = "scandir(): Argument #1 ($directory) must not contain any null bytes";
        return eval_throw_builtin_value_error(message, context, values);
    }
    let order = match order {
        Some(order) => eval_int_param(order, "scandir", 2, "sorting_order", context, values)?,
        None => SORT_ASCENDING,
    };
    let refusal = match stream_context {
        Some(stream_context) => eval_scandir_context_refusal(stream_context, context, values)?,
        None => None,
    };
    if let Some(ContextRefusal::Type(message)) = &refusal {
        return eval_throw_type_error(message, context, values);
    }
    if directory.is_empty() {
        let message = "scandir(): Argument #1 ($directory) must not be empty";
        return eval_throw_builtin_value_error(message, context, values);
    }
    if let Some(ContextRefusal::Kind(message)) = &refusal {
        return eval_throw_type_error(message, context, values);
    }
    let mut names = match eval_scandir_names(&directory, context, values)? {
        Ok(names) => names,
        Err(errno) => {
            eval_scandir_warnings(&directory, errno, values)?;
            return values.bool_value(false);
        }
    };
    match order {
        SORT_ASCENDING => names.sort_by(|left, right| eval_strcoll(left, right)),
        SORT_NONE => {}
        _ => names.sort_by(|left, right| eval_strcoll(right, left)),
    }
    let mut result = values.array_new(names.len())?;
    for (index, name) in names.iter().enumerate() {
        result = eval_array_set_indexed_bytes(result, index, name, values)?;
    }
    Ok(result)
}

/// Why a `$context` does not bind, with the message of php's `TypeError`.
enum ContextRefusal {
    /// It is neither a resource nor null.
    Type(String),
    /// It is a resource of another kind than a stream context.
    Kind(String),
}

/// Returns why `value` does not bind to `$context`, or `None` for a stream context or null. A resource compiled code created is in none of this interpreter's tables and is taken
/// on trust.
fn eval_scandir_context_refusal(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<ContextRefusal>, EvalStatus> {
    if values.is_null(value)? {
        return Ok(None);
    }
    if values.type_tag(value)? != EVAL_TAG_RESOURCE {
        let given = eval_given_type_name(value, context, values)?;
        return Ok(Some(ContextRefusal::Type(format!(
            "scandir(): Argument #3 ($context) must be of type resource or null, {given} given"
        ))));
    }
    let refused = eval_resource_is_closed(value, context, values)? || {
        let payload = eval_resource_payload(value, values)?;
        let resources = context.stream_resources();
        !resources.has_stream_context(payload)
            && (resources.is_live(payload) || resources.resource_type(payload).is_some())
    };
    Ok(refused.then(|| {
        ContextRefusal::Kind("scandir(): supplied resource is not a valid Stream-Context resource".to_string())
    }))
}

/// Reads the entry names of a directory in its own order, through a user wrapper when one is
/// registered for the path's scheme. The inner error is the `errno` of a failed open.
fn eval_scandir_names(
    directory: &[u8],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Result<Vec<Vec<u8>>, i32>, EvalStatus> {
    let path = String::from_utf8_lossy(directory);
    if let Some(handle) = eval_user_wrapper_opendir_result(&path, context, values)? {
        if values.type_tag(handle)? != EVAL_TAG_RESOURCE {
            values.release(handle)?;
            return Ok(Err(0));
        }
        let id = eval_resource_payload(handle, values)?;
        let names = eval_scandir_wrapper_names(id, context, values);
        if let Some(info) = context.stream_resources_mut().close_user_wrapper_directory(id) {
            values.release(info.object)?;
        }
        values.resource_closed(handle)?;
        values.release(handle)?;
        return names.map(Ok);
    }
    let entries = match std::fs::read_dir(std::ffi::OsStr::from_bytes(directory)) {
        Ok(entries) => entries,
        Err(error) => return Ok(Err(error.raw_os_error().unwrap_or(0))),
    };
    let mut names = vec![b".".to_vec(), b"..".to_vec()];
    // A read error ends the listing and keeps the names already read.
    names.extend(entries.map_while(Result::ok).map(|entry| entry.file_name().into_vec()));
    Ok(Ok(names))
}

/// Reads every name of an open user wrapper directory, then runs its `dir_closedir()`. php does
/// not run it when `dir_readdir()` throws.
fn eval_scandir_wrapper_names(
    id: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<Vec<u8>>, EvalStatus> {
    let mut names = Vec::new();
    while let Some(name) = eval_user_wrapper_readdir_result(id, context, values)? {
        if values.type_tag(name)? == EVAL_TAG_BOOL && !values.truthy(name)? {
            values.release(name)?;
            break;
        }
        names.push(values.string_bytes(name)?);
        values.release(name)?;
    }
    if let Some(closed) = eval_user_wrapper_closedir_result(id, context, values)? {
        values.release(closed)?;
    }
    Ok(names)
}

/// Emits php's two warnings for a directory that did not open. The first leaves the path out from
/// PHP 8.6.
fn eval_scandir_warnings(
    directory: &[u8],
    errno: i32,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let reason = unsafe { std::ffi::CStr::from_ptr(libc::strerror(errno)) }.to_string_lossy();
    let named = match crate::eval_php_profile::eval_php_version_id() {
        version if version < 80_600 => String::from_utf8_lossy(directory),
        _ => "".into(),
    };
    set_last_errno(errno);
    values.warning(&format!("scandir({named}): Failed to open directory: {reason}"))?;
    // php reads errno again for the second warning: a handler may have changed it.
    let errno = std::io::Error::last_os_error().raw_os_error().unwrap_or(errno);
    let reason = unsafe { std::ffi::CStr::from_ptr(libc::strerror(errno)) }.to_string_lossy();
    values.warning(&format!("scandir(): (errno {errno}): {reason}"))
}

/// Sets this thread's `errno`.
fn set_last_errno(errno: i32) {
    #[cfg(target_os = "linux")]
    unsafe {
        *libc::__errno_location() = errno;
    }
    #[cfg(target_vendor = "apple")]
    unsafe {
        *libc::__error() = errno;
    }
}

/// Writes one byte-string value into an indexed runtime array at a zero-based position.
pub(in crate::interpreter) fn eval_array_set_indexed_bytes(
    array: RuntimeCellHandle,
    index: usize,
    value: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = values.int(i64::try_from(index).map_err(|_| EvalStatus::RuntimeFatal)?)?;
    let value = values.string_bytes_value(value)?;
    let array = values.array_set(array, key, value)?;
    values.release(key)?;
    values.release(value)?;
    Ok(array)
}
