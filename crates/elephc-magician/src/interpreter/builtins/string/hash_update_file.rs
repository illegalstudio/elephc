//! Purpose:
//! Declarative eval registry entry for `hash_update_file`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - The file is read from the local filesystem; a `$stream_context` has no effect on a
//!   local read, but a resource that is not a stream context is refused as in PHP.

eval_builtin! {
    contract: "hash_update_file",
    area: String,
    direct: HashExtended,
    values: HashExtended,
}

use super::super::super::*;
use super::super::*;
use super::hash_support::*;

/// Applies PHP `hash_update_file($context, $filename, $stream_context = null)`.
///
/// The checks run in php-src's order: the filename's NUL bytes and the type of
/// `$stream_context` while parsing, then the finalized context, then the kind of
/// resource `$stream_context` is. A resource of the wrong kind does not stop the read.
pub(in crate::interpreter) fn eval_hash_update_file_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (hash_context, filename, stream_context) = match evaluated_args {
        [hash_context, filename] => (*hash_context, *filename, None),
        [hash_context, filename, stream_context] => {
            (*hash_context, *filename, Some(*stream_context))
        }
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let path = eval_hash_path("hash_update_file", 2, filename, context, values)?;
    let stream_context = match stream_context {
        Some(value) if !values.is_null(value)? => Some(value),
        _ => None,
    };
    if let Some(value) = stream_context {
        if values.type_tag(value)? != EVAL_TAG_RESOURCE {
            let given = eval_given_type_name(value, context, values)?;
            return eval_throw_type_error(
                &format!(
                    "hash_update_file(): Argument #3 ($stream_context) must be of type resource or null, {given} given"
                ),
                context,
                values,
            );
        }
    }
    let id = eval_hash_live_context("hash_update_file", hash_context, context, values)?;
    // A closed handle is never a stream context. Of the open ones, only a resource this
    // interpreter owns can be told apart from a stream context; one created by compiled
    // code is in none of its tables and is taken on trust.
    let refused = match stream_context {
        Some(value) if eval_resource_is_closed(value, context, values)? => true,
        Some(value) => {
            let payload = eval_resource_payload(value, values)?;
            let resources = context.stream_resources();
            !resources.has_stream_context(payload)
                && (resources.is_live(payload) || resources.resource_type(payload).is_some())
        }
        None => false,
    };
    if refused {
        // php-src raises the TypeError and goes on without a context: the file is still
        // fed, the open warning is lost to the pending exception, and the error
        // surfaces when the call returns.
        if path.is_empty() {
            return eval_throw_builtin_value_error("Path must not be empty", context, values);
        }
        if let Some(local) = eval_hash_local_path(&path) {
            let local = eval_hash_os_path(local);
            if eval_hash_is_readable_directory(&local) {
                eval_hash_read_failed_while_throwing("hash_update_file", context, values)?;
            } else if let Ok(mut file) = std::fs::File::open(&local) {
                let resources = context.resource_context_mut(id).stream_resources_mut();
                eval_hash_pump(&mut file, |chunk| {
                    resources.update_hash_context(id, chunk);
                });
            }
        }
        return eval_throw_type_error(
            "hash_update_file(): supplied resource is not a valid Stream-Context resource",
            context,
            values,
        );
    }
    match eval_hash_read_path("hash_update_file", &path, context, values)? {
        EvalHashFile::Open(mut file) => {
            let resources = context.resource_context_mut(id).stream_resources_mut();
            let mut live = true;
            let complete = eval_hash_pump(&mut file, |chunk| {
                live &= resources.update_hash_context(id, chunk);
            });
            if !complete {
                eval_hash_read_failed("hash_update_file", context, values)?;
                return values.bool_value(false);
            }
            values.bool_value(live)
        }
        EvalHashFile::OpenFailed => values.bool_value(false),
        EvalHashFile::ReadFailed => {
            eval_hash_read_failed("hash_update_file", context, values)?;
            values.bool_value(false)
        }
    }
}
