//! Purpose:
//! The `?resource $context` parameter of the path builtins: its two refusals, and the wrapper
//! that raises them around the operation.
//!
//! Called from:
//! - The home files of `copy()`, `mkdir()`, `rename()`, `rmdir()`, `scandir()` and `unlink()`.
//!
//! Key details:
//! - php-src refuses a value that is no resource while it parses the arguments. A resource of
//!   another kind raises its `TypeError` inside the operation, which goes on without a context:
//!   `unlink($file, STDIN)` deletes the file, then throws. Only a user stream wrapper is not
//!   called then.
//! - A resource compiled code created is in none of this interpreter's tables, so it is taken on
//!   trust. An accepted context is not used: user wrappers do not see one yet.

use super::super::super::*;

/// Why a `$context` does not bind, with the message of php's `TypeError`.
pub(in crate::interpreter) enum ContextRefusal {
    /// It is neither a resource nor null.
    Type(String),
    /// It is a resource of another kind than a stream context.
    Kind(String),
}

/// Returns why `value` does not bind to the `$context` at `position` of `name`, or `None`.
pub(in crate::interpreter) fn eval_context_refusal(
    name: &str,
    position: usize,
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
            "{name}(): Argument #{position} ($context) must be of type resource or null, {given} given"
        ))));
    }
    let refused = eval_resource_is_closed(value, context, values)? || {
        let payload = eval_resource_payload(value, values)?;
        let resources = context.stream_resources();
        !resources.has_stream_context(payload)
            && (resources.is_live(payload) || resources.resource_type(payload).is_some())
    };
    Ok(refused.then(|| {
        ContextRefusal::Kind(format!("{name}(): supplied resource is not a valid Stream-Context resource"))
    }))
}

/// Runs `operation` over the arguments before the `$context` at `position`, and raises the two
/// refusals of that context where php does: one before the operation, the other after it, or
/// before the method of a user stream wrapper.
pub(in crate::interpreter) fn eval_with_path_context<V: RuntimeValueOps>(
    name: &str,
    position: usize,
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut V,
    operation: impl FnOnce(&[RuntimeCellHandle], &mut ElephcEvalContext, &mut V) -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let refusal = match evaluated_args.get(position - 1) {
        Some(value) => eval_context_refusal(name, position, *value, context, values)?,
        None => None,
    };
    if let Some(ContextRefusal::Type(message)) = &refusal {
        return eval_throw_type_error(message, context, values);
    }
    if let Some(ContextRefusal::Kind(message)) = &refusal {
        let path = eval_path_string(evaluated_args[0], values)?;
        if context.stream_resources().user_stream_wrapper_class_for_path(&path).is_some() {
            return eval_throw_type_error(message, context, values);
        }
    }
    let operands = evaluated_args.len().min(position - 1);
    let result = operation(&evaluated_args[..operands], context, values)?;
    if let Some(ContextRefusal::Kind(message)) = &refusal {
        values.release(result)?;
        return eval_throw_type_error(message, context, values);
    }
    Ok(result)
}

/// Evaluates the arguments of a direct call in source order.
pub(in crate::interpreter) fn eval_path_arguments(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    args.iter().map(|arg| eval_expr(arg, context, scope, values)).collect()
}
