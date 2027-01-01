//! Purpose:
//! Runs generator functions in interpreted code: a call returns a compiled `Generator` that
//! drives the function body inside a runtime fiber.
//!
//! Called from:
//! - Statement execution, for the body of a function that yields.
//! - Expression evaluation, for `yield` and `yield from`.
//!
//! Key details:
//! - The body becomes a closure over the call's locals, so it runs through ordinary closure
//!   execution; the generator itself is a compiled one, with all of PHP's generator rules.
//! - Each `yield` suspends the body's fiber with a message the compiled driver turns into its
//!   own `yield`; the value or exception sent in comes back through the same suspension.

use super::super::*;
use super::super::builtins::collection_builder::EvalArrayBuilder;
use crate::context::{EvalClosureCaptureBinding, EvalGeneratorCall};
use crate::diagnostic_site::DiagnosticSite;

/// Compiled driver that turns a body closure into a `Generator`.
const DRIVER: &str = "__elephc_eval_generator";

/// Compiled entry that suspends the body's fiber with one message.
const YIELD_HELPER: &str = "__elephc_eval_yield";

/// Compiled dispatcher for the methods of a `Generator`.
const METHOD_HELPER: &str = "__elephc_eval_generator_method";

/// Message kinds, spelled with a leading NUL so no suspended PHP value is mistaken for one.
const YIELD_MESSAGE: &str = "\0yield";
const DELEGATE_MESSAGE: &str = "\0from";

/// Returns the generator for one call of a function whose body yields.
pub(in crate::interpreter) fn eval_generator_call(
    body: &[EvalStmt],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(driver) = context.native_function(DRIVER) else {
        return eval_throw_error("Generators are not available in this eval() program", context, values);
    };
    let name = context.current_function().unwrap_or("{closure}").to_string();
    let mut function = EvalFunction::new(name, Vec::new(), body.to_vec())
        .with_strict_types(context.strict_types());
    // The body runs when first stepped, possibly from another file than the one declaring it.
    function.declared_in(crate::diagnostic_site::current_file());

    let mut captures = Vec::new();
    let mut receiver = None;
    for (name, cell) in scope.visible_entries() {
        if name == "this" {
            receiver = Some(cell);
            continue;
        }
        let by_ref = scope.entry(&name).is_some_and(|entry| entry.flags().by_ref);
        let target = if !by_ref {
            None
        } else if values.is_reference(cell)? {
            Some(EvalReferenceTarget::Cell { cell })
        } else {
            scope.reference_target(&name).cloned()
        };
        captures.push(EvalClosureCaptureBinding::new(name, cell.borrowed(), target));
    }
    let mut call = context.current_function_args().map(|frame| EvalGeneratorCall {
        regular_params: (0..frame.regular_param_count())
            .filter_map(|position| frame.regular_param(position).map(str::to_string))
            .collect(),
        actual_count: frame.actual_count(),
        surplus: (0..frame.actual_count()).filter_map(|position| frame.surplus_arg(position)).collect(),
        called_class: context.current_called_class_scope().map(str::to_string),
        ..EvalGeneratorCall::default()
    }).unwrap_or_default();
    context.keep_magic_scope(&mut call);
    let class = context.current_class_scope().map(str::to_string);
    let closure = EvalClosure::new(function, captures, false)
        .with_creating_class(class.as_deref())
        .with_generator_call(call);
    let name = context.define_closure(closure);
    let target = match (receiver, class) {
        (None, None) => EvalClosureObjectTarget::Named(name),
        (bound_this, bound_scope) => EvalClosureObjectTarget::BoundNamed { name, bound_this, bound_scope },
    };
    let body = eval_closure_object_expr(target, context, values)?;
    let arguments = vec![EvaluatedCallArg { evaluation_owner: None, name: None, value: body, ref_target: None }];
    let generator = bind_evaluated_native_function_args(&driver, arguments, context, values)
        .and_then(|bound| eval_native_function_with_values(driver, bound, context, values));
    let released = eval_release_value(context, values, body);
    let generator = generator?;
    released?;
    Ok(generator)
}

/// Evaluates `yield`, returning what the generator is sent.
pub(in crate::interpreter) fn eval_yield(
    key: Option<&EvalExpr>,
    value: Option<&EvalExpr>,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = match key {
        Some(key) => Some(eval_owned_expr(key, context, scope, values)?),
        None => None,
    };
    let value = match value.map(|value| eval_owned_expr(value, context, scope, values)) {
        Some(Ok(value)) => Some(value),
        Some(Err(status)) => {
            // The key is already owned, so a throwing value must not strand it.
            if let Some(key) = key {
                eval_release_value(context, values, key)?;
            }
            return Err(status);
        }
        None => None,
    };
    suspend_with_pair(key, value, false, context, scope, values)
}

/// Evaluates `yield from`, returning a delegated generator's return value.
pub(in crate::interpreter) fn eval_yield_from(
    source: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let source = eval_owned_expr(source, context, scope, values)?;
    let delegated = delegate(source, context, scope, values);
    let released = eval_release_value(context, values, source);
    let result = delegated?;
    released?;
    Ok(result)
}

/// Delegates to one evaluated `yield from` operand.
fn delegate(
    source: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(source)?;
    if tag == EVAL_TAG_ARRAY || tag == EVAL_TAG_ASSOC {
        delegate_array(source, context, scope, values)?;
        return values.null();
    }
    if tag == EVAL_TAG_OBJECT {
        let identity = values.object_identity(source)?;
        let class = context.dynamic_object_class(identity).map(|class| class.name().to_string());
        // A generator hands its sends, throws and return value through the compiled driver.
        if class.is_none() && values.object_is_a(source, "Generator", false)? {
            let mut message = EvalArrayBuilder::indexed(values, 2)?;
            message.index(0, |values| values.string(DELEGATE_MESSAGE))?;
            message.index(1, |values| values.retain(source))?;
            let message = message.finish();
            return suspend(message, context, scope, values);
        }
        // A method name alone does not make an object traversable: PHP asks for the interface.
        if eval_foreach_object_is_a(source, "IteratorAggregate", context, values)? {
            let inner = eval_aggregate_iterator(source, context, values)?;
            let delegated = delegate(inner, context, scope, values);
            let released = eval_release_value(context, values, inner);
            let result = delegated?;
            released?;
            return Ok(result);
        }
        if eval_foreach_object_is_a(source, "Iterator", context, values)? {
            delegate_iterator(source, context, scope, values)?;
            return values.null();
        }
    }
    eval_throw_error("Can use \"yield from\" only with arrays and Traversables", context, values)
}

/// Yields every pair of an array, as it was when the delegation started.
fn delegate_array(
    source: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for position in 0..values.array_len(source)? {
        let key = values.array_iter_key(source, position)?;
        let value = match values.array_iter_value(source, position) {
            Ok(value) => value,
            Err(status) => {
                let _ = eval_release_value(context, values, key);
                return Err(status);
            }
        };
        let sent = suspend_with_pair(Some(key), Some(value), true, context, scope, values)?;
        eval_release_value(context, values, sent)?;
    }
    Ok(())
}

/// Yields every pair of an `Iterator`.
fn delegate_iterator(
    source: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let step = |method: &str, context: &mut ElephcEvalContext, values: &mut _| {
        eval_method_call_result(source, method, Vec::new(), context, values)
    };
    let rewound = eval_traversal_rewind(source, context, values)?;
    eval_release_value(context, values, rewound)?;
    loop {
        let valid = step("valid", context, values)?;
        let more = values.truthy(valid);
        eval_release_value(context, values, valid)?;
        if !more? {
            return Ok(());
        }
        let value = step("current", context, values)?;
        let key = match step("key", context, values) {
            Ok(key) => key,
            Err(status) => {
                eval_release_value(context, values, value)?;
                return Err(status);
            }
        };
        let sent = suspend_with_pair(Some(key), Some(value), true, context, scope, values)?;
        eval_release_value(context, values, sent)?;
        let advanced = step("next", context, values)?;
        eval_release_value(context, values, advanced)?;
    }
}

/// Suspends with one pair, taking over the evaluated key and value.
fn suspend_with_pair(
    key: Option<RuntimeCellHandle>,
    value: Option<RuntimeCellHandle>,
    delegated: bool,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (mut key, mut value) = (key, value);
    let message = yield_message(&mut key, &mut value, delegated, values);
    let message = match message {
        Ok(message) => message,
        Err(status) => {
            // Whatever the message did not take over is still this function's to release.
            for cell in [key, value].into_iter().flatten() {
                let _ = eval_release_value(context, values, cell);
            }
            return Err(status);
        }
    };
    suspend(message, context, scope, values)
}

/// Builds the message of one yield, taking `key` and `value` out as it takes them over.
fn yield_message(
    key: &mut Option<RuntimeCellHandle>,
    value: &mut Option<RuntimeCellHandle>,
    delegated: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let keyed = key.is_some();
    let mut message = EvalArrayBuilder::indexed(values, 5)?;
    message.index(0, |values| values.string(YIELD_MESSAGE))?;
    message.index(1, |values| values.bool_value(keyed))?;
    message.index(2, |values| key.take().map_or_else(|| values.null(), Ok))?;
    message.index(3, |values| value.take().map_or_else(|| values.null(), Ok))?;
    message.index(4, |values| values.bool_value(delegated))?;
    Ok(message.finish())
}

/// Suspends the body's fiber with `message`, keeping the body's own activation across it.
fn suspend(
    message: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(depths) = scope.generator_depths() else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let site = DiagnosticSite::current();
    let arguments = vec![EvaluatedCallArg { evaluation_owner: None, name: None, value: message, ref_target: None }];
    let Some(helper) = context.native_function(YIELD_HELPER) else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let mut resumer = scope.generator_resumer_strict_types().unwrap_or_default();
    let sent = context.yielding(depths, &mut resumer, |context| {
        bind_evaluated_native_function_args(&helper, arguments, context, values)
            .and_then(|bound| eval_native_function_with_values(helper, bound, context, values))
    });
    scope.set_generator_resumer_strict_types(resumer);
    site.publish();
    let released = eval_release_value(context, values, message);
    let sent = sent?;
    released?;
    Ok(sent)
}

/// Runs one method of a compiled `Generator`, `None` when this is not such a call.
pub(in crate::interpreter) fn eval_generator_method_call(
    object: RuntimeCellHandle,
    method_name: &str,
    args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let method = method_name.to_ascii_lowercase();
    let accepted = match method.as_str() {
        "send" | "throw" => args.len() == 1,
        "current" | "key" | "next" | "rewind" | "valid" | "getreturn" => args.is_empty(),
        _ => false,
    };
    if !accepted || !eval_foreach_object_is_a(object, "Generator", context, values)? {
        return Ok(None);
    }
    // The helper takes the argument by position, so its name is checked here.
    if let Some(name) = args.first().and_then(|argument| argument.name.as_ref()) {
        let parameter = if method == "send" { "value" } else { "exception" };
        if name != parameter {
            let message = format!("Unknown named parameter ${name}");
            return eval_throw_error(&message, context, values);
        }
    }
    let Some(helper) = context.native_function(METHOD_HELPER) else {
        return Ok(None);
    };
    let sent = args.first().map(|argument| argument.value);
    eval_generator_helper(helper, object, &method, sent, context, values).map(Some)
}

/// Runs one operation of the compiled `Generator` method helper, borrowing `object` and `sent`.
fn eval_generator_helper(
    helper: NativeFunction,
    object: RuntimeCellHandle,
    method: &str,
    sent: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let method = values.string(method)?;
    let (sent, owned) = match sent {
        Some(sent) => (sent, false),
        None => match values.null() {
            Ok(null) => (null, true),
            Err(status) => {
                let _ = values.release(method);
                return Err(status);
            }
        },
    };
    let arguments = [object, method, sent]
        .into_iter()
        .map(|value| EvaluatedCallArg {
            evaluation_owner: None,
            name: None,
            value: value.borrowed(),
            ref_target: None,
        })
        .collect();
    let site = DiagnosticSite::current();
    let result = bind_evaluated_native_function_args(&helper, arguments, context, values)
        .and_then(|bound| eval_native_function_with_values(helper, bound, context, values));
    site.publish();
    values.release(method)?;
    if owned {
        values.release(sent)?;
    }
    result
}

/// Opens a traversal of `iterator`, as `foreach` does: a `Generator` that already finished is
/// refused, and every other iterator is rewound.
pub(in crate::interpreter) fn eval_traversal_rewind(
    iterator: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if eval_foreach_object_is_a(iterator, "Generator", context, values)? {
        if let Some(helper) = context.native_function(METHOD_HELPER) {
            return eval_generator_helper(helper, iterator, "traverse", None, context, values);
        }
    }
    eval_method_call_result(iterator, "rewind", Vec::new(), context, values)
}
