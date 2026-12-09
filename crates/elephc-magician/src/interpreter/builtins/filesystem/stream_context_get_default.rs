//! Purpose:
//! Declarative eval registry entry for `stream_context_get_default`.
//!
//! Called from:
//! - `crate::interpreter::builtins::filesystem`.
//!
//! Key details:
//! - Returns the host default stream context resource, sharing its options through the runtime bridge.

eval_builtin! {
    contract: "stream_context_get_default",
    area: Filesystem,
    direct: Filesystem,
    values: Filesystem,
}

use super::super::super::*;

/// Evaluates `stream_context_get_default($options = null)`.
pub(in crate::interpreter) fn eval_stream_context_get_default_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if args.len() > 1 {
        return Err(EvalStatus::RuntimeFatal);
    }
    let mut evaluated = Vec::with_capacity(args.len());
    for arg in args {
        evaluated.push(eval_expr(arg, context, scope, values)?);
    }
    eval_stream_context_get_default_declared_values_result(&evaluated, context, values)
}

/// Returns the default context after validating already evaluated arguments.
pub(in crate::interpreter) fn eval_stream_context_get_default_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if evaluated_args.len() > 1 {
        return Err(EvalStatus::RuntimeFatal);
    }
    if let Some(options) = evaluated_args.first() {
        eval_default_context_install_options(*options, values)?;
    }
    eval_stream_context_get_default_result(context, values)
}

/// Returns the host's default stream context resource: the same resource, id and options a
/// compiled `stream_context_get_default()` reports, shared through the runtime bridge.
pub(in crate::interpreter) fn eval_stream_context_get_default_result(
    _context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    values.resource(crate::stream_resources::EVAL_DEFAULT_CONTEXT_PAYLOAD)
}

/// Installs an options array on the host's default context; null leaves it unchanged.
pub(in crate::interpreter) fn eval_default_context_install_options(
    options: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if values.type_tag(options)? == EVAL_TAG_NULL {
        return Ok(());
    }
    if !values.is_array_like(options)? {
        return Err(EvalStatus::RuntimeFatal);
    }
    // php merges the new wrapper options into the default context's: categories and options
    // already present are overwritten, every other one is kept.
    let current = values.runtime_context_options(crate::stream_resources::EVAL_DEFAULT_CONTEXT_PAYLOAD)?;
    let merged = values.assoc_new(0)?;
    if let Some(current) = current {
        let copied = copy_array_entries(merged, current, values);
        let _ = values.release(current);
        copied?;
    }
    let len = values.array_len(options)?;
    for position in 0..len {
        let wrapper = values.array_iter_key(options, position)?;
        let incoming = values.array_get(options, wrapper)?;
        let entry = if values.is_array_like(incoming)? {
            let child = values.assoc_new(0)?;
            let existing = values.array_get(merged, wrapper)?;
            if values.is_array_like(existing)? {
                copy_array_entries(child, existing, values)?;
            }
            let _ = values.release(existing);
            copy_array_entries(child, incoming, values)?;
            let _ = values.release(incoming);
            child
        } else {
            incoming
        };
        values.array_set(merged, wrapper, entry)?;
        let _ = values.release(entry);
        let _ = values.release(wrapper);
    }
    values.runtime_set_context_options(crate::stream_resources::EVAL_DEFAULT_CONTEXT_PAYLOAD, merged)?;
    let _ = values.release(merged);
    Ok(())
}

/// Copies every entry of `source` into `target`, preserving keys.
fn copy_array_entries(
    target: RuntimeCellHandle,
    source: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let len = values.array_len(source)?;
    for position in 0..len {
        let key = values.array_iter_key(source, position)?;
        let element = values.array_get(source, key)?;
        let stored = values.array_set(target, key, element);
        let _ = values.release(element);
        let _ = values.release(key);
        stored?;
    }
    Ok(())
}
