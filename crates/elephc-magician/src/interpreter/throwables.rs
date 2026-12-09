//! Purpose:
//! Builds PHP Throwable objects for interpreter paths that need catchable runtime errors.
//!
//! Called from:
//! - `crate::interpreter::statements` and dynamic dispatch helpers.
//!
//! Key details:
//! - Helpers schedule the object in `ElephcEvalContext` and return `UncaughtThrowable`
//!   so surrounding try/catch execution can consume it.

use super::*;

/// Records why the interpreter is about to fail, with the PHP location that asked for it.
///
/// The bridge status the caller returns carries a number and nothing else, so the description
/// travels beside it and `__elephc_eval_report_runtime_fatal` prints the pair. Only failures
/// that are NOT Throwables need this: a Throwable already names itself.
///
/// The line is the one the failing STATEMENT was written on. It used to be dropped whenever an
/// included file was executing, because a context's call site was the `include` that started the
/// file and naming the top of a file for a failure forty lines down is worse than naming nothing.
/// `EvalStmt::SourceLine` markers moved the call site to the statement being executed, so the
/// number is now the one php prints and there is nothing left to suppress.
pub(in crate::interpreter) fn note_eval_runtime_failure(
    what: impl Into<String>,
    context: &ElephcEvalContext,
) {
    let (file, _, line, _) = context.call_site();
    crate::errors::note_eval_runtime_failure(what, file, Some(line));
}

/// Constructs a builtin exception, releasing borrowed constructor operands before publishing its owner.
pub(in crate::interpreter) fn eval_throw_builtin_exception<T>(
    class_name: &str,
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_builtin_exception_with_code_and_previous(class_name, message, 0, None, context, values)
}

/// [`eval_throw_builtin_exception`] with an explicit `$code` (JsonException carries the error).
pub(in crate::interpreter) fn eval_throw_builtin_exception_with_code<T>(
    class_name: &str,
    message: &str,
    code: i64,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_builtin_exception_with_code_and_previous(class_name, message, code, None, context, values)
}

/// Passes an optional borrowed previous exception through the builtin Throwable constructor.
pub(in crate::interpreter) fn eval_throw_builtin_exception_with_previous<T>(
    class_name: &str,
    message: &str,
    previous: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_builtin_exception_with_code_and_previous(class_name, message, 0, previous, context, values)
}

/// Constructs a builtin exception with an explicit `$code` and an optional borrowed previous.
pub(in crate::interpreter) fn eval_throw_builtin_exception_with_code_and_previous<T>(
    class_name: &str,
    message: &str,
    code: i64,
    previous: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    let exception = values.new_object(class_name)?;
    // A throwable records its source at allocation, before any constructor runs; a user `new`
    // does it through `initialize_native_throwable_source`. An error the interpreter raises
    // itself ("Call to undefined method") skipped that, so it carried an empty file and line 0,
    // and Symfony's console printed `In n/a line n/a:` where php names the failing statement.
    if let Err(status) = initialize_native_throwable_source(exception, context, values) {
        let _ = eval_release_value(context, values, exception);
        return Err(status);
    }
    let constructed = (|| {
        let message = values.string(message)?;
        with_eval_value_lease(message, context, values, |message, context, values| {
            let code = values.int(code)?;
            with_eval_value_lease(code, context, values, |code, _, values| {
                let mut args = vec![message, code];
                args.extend(previous);
                values.construct_object(exception, args)
            })
        })
    })();
    if let Err(status) = constructed {
        let _ = eval_release_value(context, values, exception);
        return Err(status);
    }
    context.set_pending_throw(exception);
    Err(EvalStatus::UncaughtThrowable)
}

/// Creates and schedules an `Error` through eval's normal Throwable channel.
pub(in crate::interpreter) fn eval_throw_error<T>(
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_builtin_exception("Error", message, context, values)
}

/// Creates and schedules a `FiberError` through eval's normal Throwable channel.
pub(in crate::interpreter) fn eval_throw_fiber_error<T>(
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_builtin_exception("FiberError", message, context, values)
}

/// Rejects Fiber methods that would switch execution contexts inside a Magician handler.
pub(in crate::interpreter) fn eval_reject_fiber_switch_during_pcntl_dispatch(
    class_name: &str,
    method_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let is_fiber = class_name
        .trim_start_matches('\\')
        .eq_ignore_ascii_case("Fiber");
    let switches_context = ["start", "resume", "throw", "suspend"]
        .iter()
        .any(|method| method_name.eq_ignore_ascii_case(method));
    if is_fiber
        && switches_context
        && crate::context::pcntl_runtime::fiber_dispatching()
    {
        return eval_throw_fiber_error(
            "Cannot switch fibers in current execution context",
            context,
            values,
        );
    }
    Ok(())
}

/// Rejects a switching method on an actual runtime or eval-declared Fiber receiver.
pub(in crate::interpreter) fn eval_reject_fiber_object_switch_during_pcntl_dispatch(
    object: RuntimeCellHandle,
    method_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Ok(identity) = values.object_identity(object) else {
        return Ok(());
    };
    let class_name = match context.dynamic_object_class(identity) {
        Some(class) => class.name().to_string(),
        None => runtime_object_class_name(object, values)?,
    };
    eval_reject_fiber_switch_during_pcntl_dispatch(
        &class_name,
        method_name,
        context,
        values,
    )
}

/// Names a value the way PHP's argument `TypeError` does (`zend_zval_value_name()`):
/// `null`, `true` / `false`, the zend scalar names (`int`, `float`, `string`, `array`), a
/// compiled closure's `Closure`, or an object's class — never `gettype()`'s `integer` /
/// `double` / `boolean`. An eval-declared class is looked up in the dynamic-object registry
/// first, since its backing runtime cell is a `stdClass`.
pub(in crate::interpreter) fn eval_given_type_name(
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let tag = values.type_tag(value)?;
    if tag == EVAL_TAG_OBJECT {
        let identity = values.object_identity(value)?;
        if let Some(name) = context.dynamic_object_class_name(identity) {
            return Ok(name);
        }
        let class_name = values.object_class_name(value)?;
        let copied = values.string_bytes(class_name);
        let retired = values.release(class_name);
        let bytes = copied?;
        retired?;
        return Ok(String::from_utf8_lossy(&bytes).into_owned());
    }
    let name = match tag {
        EVAL_TAG_NULL => "null",
        EVAL_TAG_BOOL if values.truthy(value)? => "true",
        EVAL_TAG_BOOL => "false",
        EVAL_TAG_INT => "int",
        EVAL_TAG_FLOAT => "float",
        EVAL_TAG_STRING => "string",
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => "array",
        EVAL_TAG_RESOURCE => "resource",
        EVAL_TAG_CALLABLE => "Closure",
        _ => "mixed",
    };
    Ok(name.to_string())
}

/// Creates and schedules a `TypeError` through eval's normal Throwable channel.
pub(in crate::interpreter) fn eval_throw_type_error<T>(
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_builtin_exception("TypeError", message, context, values)
}

/// Creates and schedules an `ArgumentCountError` through eval's normal Throwable channel.
pub(in crate::interpreter) fn eval_throw_argument_count_error<T>(
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    let exception = values.new_object("ArgumentCountError")?;
    let mut owners = Vec::new();
    let constructed = (|| {
        let message = values.string(message)?;
        owners.push(message);
        let code = values.int(0)?;
        owners.push(code);
        values.construct_object(exception, vec![message, code])
    })();
    let mut cleanup = Ok(());
    for owner in owners.into_iter().rev() {
        if let Err(status) = values.release(owner) { cleanup = Err(status); }
    }
    if let Err(status) = constructed.and(cleanup) {
        let _ = values.release(exception);
        return Err(status);
    }
    context.set_pending_throw(exception);
    Err(EvalStatus::UncaughtThrowable)
}

/// Creates and schedules a `ValueError` through eval's normal Throwable channel.
pub(in crate::interpreter) fn eval_throw_builtin_value_error<T>(
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_builtin_exception("ValueError", message, context, values)
}

/// Creates and schedules a `DivisionByZeroError` through eval's normal Throwable channel.
pub(in crate::interpreter) fn eval_throw_builtin_division_by_zero_error<T>(
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_builtin_exception("DivisionByZeroError", message, context, values)
}

/// Creates and schedules a `RuntimeException` through eval's normal Throwable channel.
///
/// Feature-gated: today's callers are all `crate::interpreter::builtins::curl` allocation-
/// and libcurl-failure paths (`curl_escape`/`curl_unescape`'s encode/decode failure,
/// `curl_init`'s easy-handle allocation failure, `curl_copy_handle`'s duplication
/// failure), which exist only under the `curl` feature — see that module's own doc for
/// why.
#[cfg(feature = "curl")]
pub(in crate::interpreter) fn eval_throw_runtime_exception<T>(
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    eval_throw_builtin_exception("RuntimeException", message, context, values)
}
