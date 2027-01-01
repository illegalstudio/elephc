//! Purpose:
//! Runs `Fiber` in interpreted code on the compiled runtime's fibers.
//!
//! Called from:
//! - `new` expression evaluation and method dispatch.
//!
//! Key details:
//! - Construction and instance methods go through helpers the program compiles beside any
//!   interpreted `eval()`; `Fiber::suspend()` and `getCurrent()` are ordinary static calls.
//! - A wrong argument count is left to ordinary dispatch.
//! - Named arguments of `resume()` and `throw()` bind to PHP's parameter names; those of
//!   `start()` travel as one array under a method name that raises its compiled wrapper's flag.

use super::super::builtins::collection_builder::EvalArrayBuilder;
use super::super::*;
use crate::diagnostic_site::DiagnosticSite;

/// Most arguments `start()` forwards from evaluated code.
const MAX_START_ARGUMENTS: usize = 7;

/// Constructs a `Fiber` over an evaluated callable, `None` when the program has no helper.
pub(in crate::interpreter) fn eval_new_fiber_object(
    args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(helper) = context.native_function("__elephc_eval_fiber") else {
        return Ok(None);
    };
    // The helper wraps the callback in a closure, so PHP's refusal has to happen here.
    if let [argument] = args {
        if argument.name.as_deref().is_none_or(|name| name == "callback") {
            eval_validate_builtin_callback(
                argument.value, "Fiber::__construct", 1, "callback", false,
                None, context, values,
            )?;
        }
    }
    let helper = helper.with_public_name("Fiber::__construct");
    let bound = bind_evaluated_native_function_args(&helper, args.to_vec(), context, values)?;
    let fiber = eval_native_function_with_values(helper, bound, context, values)?;
    if let Err(status) = values.evaluated_fiber_flag(fiber, true) {
        let _ = values.release(fiber);
        return Err(status);
    }
    Ok(Some(fiber))
}

/// Builds the array `resume()`, `throw()` or `start()` forwards, binding named arguments; the
/// flag says it holds named arguments of `start()`.
fn forwarded_fiber_arguments(
    object: RuntimeCellHandle,
    method: &str,
    args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, bool), EvalStatus> {
    let parameter = match method {
        "resume" => "value",
        "throw" => "exception",
        _ => "",
    };
    if method != "start" {
        if let Some(name) = args.iter().find_map(|arg| arg.name.as_ref()) {
            if name != parameter {
                let message = format!("Unknown named parameter ${name}");
                return throwables::eval_throw_error(&message, context, values);
            }
        }
    }
    let named = method == "start" && args.iter().any(|arg| arg.name.is_some());
    // A fiber built here binds the names in its own callable. A compiled one hands the whole
    // container to its callable's invoker instead.
    let compiled = named && !values.evaluated_fiber_flag(object, false)?;
    if compiled {
        values.fiber_named_start(object)?;
    }
    let mut forwarded = EvalArrayBuilder::assoc(values, args.len())?;
    let mut position = 0;
    for arg in args {
        forwarded.entry(
            |values| values.retain(arg.value),
            |values, _| match &arg.name {
                Some(name) if named => values.string(name),
                _ => {
                    position += 1;
                    values.int(position - 1)
                }
            },
        )?;
    }
    let forwarded = forwarded.finish();
    if !compiled {
        return Ok((forwarded, named));
    }
    let cell = match values.array_new(1) {
        Ok(cell) => cell,
        Err(status) => {
            let _ = values.release(forwarded);
            return Err(status);
        }
    };
    let mut container = EvalArrayBuilder::from_owned(values, cell);
    container.entry(|_| Ok(forwarded), |values, _| values.int(0))?;
    Ok((container.finish(), false))
}

/// Runs one instance method on a `Fiber`, `None` when this is not such a call.
pub(in crate::interpreter) fn eval_fiber_method_call(
    object: RuntimeCellHandle,
    method_name: &str,
    args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let method = method_name.to_ascii_lowercase();
    let accepted = match method.as_str() {
        "start" => args.len() <= MAX_START_ARGUMENTS,
        "resume" => args.len() <= 1,
        "throw" => args.len() == 1,
        "getreturn" | "isstarted" | "issuspended" | "isrunning" | "isterminated" => args.is_empty(),
        _ => false,
    };
    if !accepted || !eval_foreach_object_is_a(object, "Fiber", context, values)? {
        return Ok(None);
    }
    let Some(helper) = context.native_function("__elephc_eval_fiber_method") else {
        return Ok(None);
    };
    let (forwarded, named) = forwarded_fiber_arguments(object, &method, args, context, values)?;
    let method = match values.string(if named { "startnamed" } else { &method }) {
        Ok(method) => method,
        Err(status) => {
            let _ = values.release(forwarded);
            return Err(status);
        }
    };
    let arguments = [object, method, forwarded]
        .into_iter()
        .map(|value| EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value: value.borrowed(),
            ref_target: None,
        })
        .collect();
    let switch = ["start", "resume", "throw"]
        .into_iter()
        .find(|name| name.eq_ignore_ascii_case(method_name));
    let mut traced = ElephcEvalScope::new();
    for (position, argument) in args.iter().enumerate() {
        traced.set(position.to_string(), argument.value, ScopeCellOwnership::Borrowed);
    }
    let saved = switch.map(|name| context.enter_fiber(name, &traced, args.len()));
    let site = DiagnosticSite::current();
    let result = bind_evaluated_native_function_args(&helper, arguments, context, values)
        .and_then(|bound| eval_native_function_with_values(helper, bound, context, values));
    if let Some(saved) = saved {
        context.leave_fiber(saved);
        site.publish();
    }
    values.release(method)?;
    values.release(forwarded)?;
    result.map(Some)
}

/// Answers `Fiber::getCurrent()`, `None` for any other method or without the helper.
///
/// The compiled runtime knows which Fiber is running, so the helper asks it from there.
pub(in crate::interpreter) fn eval_current_fiber(
    class_name: &str,
    method_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !class_name.trim_start_matches('\\').eq_ignore_ascii_case("Fiber")
        || !method_name.eq_ignore_ascii_case("getCurrent")
    {
        return Ok(None);
    }
    let Some(helper) = context.native_function("__elephc_eval_current_fiber") else {
        return Ok(None);
    };
    let bound = bind_evaluated_native_function_args(&helper, Vec::new(), context, values)?;
    eval_native_function_with_values(helper, bound, context, values).map(Some)
}
