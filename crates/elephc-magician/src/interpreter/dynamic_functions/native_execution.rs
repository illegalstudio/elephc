//! Purpose:
//! Executes registered native functions and balances temporary argument arrays.
//!
//! Called from:
//! - Dynamic function dispatch after native signature binding.
//!
//! Key details:
//! - By-reference writeback and temporary runtime-cell ownership are handled together.
//! - The container holds exactly what the caller supplied: the binder truncates the trailing
//!   optionals the caller omitted, and appends surplus positional arguments past the declared
//!   parameters. The descriptor invoker applies the omitted defaults itself, so the arity gate
//!   only checks the mandatory prefix.
//! - The container is INDEXED unless the binder recorded a string key, which only an unknown
//!   named argument absorbed by a source-declared variadic can produce. Then it is associative,
//!   with every positional entry keeping its own integer key ahead of every string key, which is
//!   the order the invoker's container validation requires.

use super::*;
use crate::context::push_native_frame_context;
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};

/// Evaluates a registered AOT function through its descriptor-compatible invoker.
pub(in crate::interpreter) fn eval_native_function(
    function: NativeFunction,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    caller_scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let function = strict_entry_point(function, context);
    let modes = CallArgumentModes::for_native_function(&function);
    with_eval_call_arguments_with_modes(args, &modes, context, caller_scope, values, |arguments, context, _, values| {
        let bound = bind_evaluated_native_function_args(&function, arguments, context, values)?;
        eval_native_function_with_values(function, bound, context, values)
    })
}

/// Returns the compiled entry point a `strict_types` fragment calls in place of `function`.
///
/// The cookie functions and `ob_gzhandler()` keep nullable parameters for coercive callers, so
/// their `TypeError` for strict code comes from a wrapper the response prelude compiles beside them. The wrapper keeps
/// the public name, so argument errors name the function the fragment called.
fn strict_entry_point(function: NativeFunction, context: &ElephcEvalContext) -> NativeFunction {
    if !context.strict_types() {
        return function;
    }
    let Some(wrapper) = strict_wrapper_of(function.name()) else {
        return function;
    };
    match context.native_function(wrapper) {
        Some(wrapper) => wrapper.with_public_name(function.name()),
        None => function,
    }
}

/// Names the compiled `strict_types` entry point of one response function.
fn strict_wrapper_of(name: &str) -> Option<&'static str> {
    match name.trim_start_matches('\\').to_ascii_lowercase().as_str() {
        "setcookie" => Some("__elephc_setcookie_strict"),
        "setrawcookie" => Some("__elephc_setrawcookie_strict"),
        "ob_gzhandler" => Some("__elephc_ob_gzhandler_strict"),
        _ => None,
    }
}

/// Returns the callable a `strict_types` fragment invokes in place of `callback`, for the calls
/// php compiles in the fragment itself: `$send(...)`, `call_user_func()` and
/// `call_user_func_array()`. A callback an internal function runs stays coercive.
pub(in crate::interpreter) fn strict_user_callback(
    callback: &EvaluatedCallable,
    context: &ElephcEvalContext,
) -> Option<EvaluatedCallable> {
    if !context.strict_types() {
        return None;
    }
    let EvaluatedCallable::Named { name, display_name } = callback else {
        return None;
    };
    let wrapper = strict_wrapper_of(name)?;
    context.native_function(wrapper)?;
    Some(EvaluatedCallable::Named { name: wrapper.to_string(), display_name: display_name.clone() })
}

/// Invokes a registered AOT function after its arguments have been bound and staged.
pub(in crate::interpreter) fn eval_native_function_with_values(
    function: NativeFunction,
    bound_args: BoundNativeFunctionArgs,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let _native_context = push_native_frame_context(context);
    let result = with_runtime_owners(&bound_args.values, ||
        invoke_native_function_with_staged_args(&function, &bound_args, context, values));
    finish_eval_argument_values(result, bound_args.values, context, values)
}

/// Invokes the native descriptor while keeping binder-owned cells alive through writeback.
fn invoke_native_function_with_staged_args(
    function: &NativeFunction,
    bound_args: &BoundNativeFunctionArgs,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !function.bridge_supported() {
        cleanup_native_function_ref_args(bound_args, values)?;
        return Err(EvalStatus::RuntimeFatal);
    }
    // `required_param_count()` already stops at the variadic slot for a variadic signature, so
    // one gate covers both shapes.
    if bound_args.values.len() < function.required_param_count() {
        cleanup_native_function_ref_args(bound_args, values)?;
        return Err(EvalStatus::RuntimeFatal);
    }
    if function.name().eq_ignore_ascii_case("pg_fetch_object") && context.native_function("pg_connect").is_some() {
        if let Some(result) = eval_pgsql_fetch_object(&bound_args.values, context, values)? {
            return Ok(result);
        }
    }
    let arg_array = match build_native_function_arg_array(bound_args, values) {
        Ok(arg_array) => arg_array,
        Err(status) => {
            cleanup_native_function_ref_args(bound_args, values)?;
            return Err(status);
        }
    };
    let arg_array = RuntimeOwnerSlot::new(arg_array);
    with_runtime_owners(&arg_array, || {
        if let Err(status) = pin_native_call_evaluation_owners(bound_args, context, values) {
            let _ = values.release(arg_array.take());
            let _ = cleanup_native_function_ref_args(bound_args, values);
            return Err(status);
        }
        let result = unsafe { function.call(arg_array.borrowed(), context.strict_types()) };
        // Transfer a native exception before any cleanup can run another destructor.
        let result = values.native_call_result(result);
        let writeback = write_back_native_function_ref_args(bound_args, context, values);
        let result = match (result, writeback) {
            (Err(status), _) => Err(status),
            (Ok(value), Err(status)) => {
                let _ = eval_release_value(context, values, value);
                Err(status)
            }
            (Ok(value), Ok(())) => Ok(value),
        };
        let result = finish_eval_argument_values(result, [arg_array.take()], context, values)?;
        eval_declared_native_return_value(
            Some(function.name()), function.return_type(), None, None, result, context, values,
        )
    })
}

/// Builds the runtime container passed to descriptor-compatible native invokers.
///
/// Every staged value is inserted under its own key: its container position when the binder
/// recorded none, or the argument's PHP name when it is an unknown named argument a
/// source-declared variadic absorbs. The key cell is a temporary this function owns; `array_set`
/// only borrows it, and the container retains the value, so the key is released either way and
/// the staged value keeps the single owner staging gave it.
pub(in crate::interpreter) fn build_native_function_arg_array(
    bound_args: &BoundNativeFunctionArgs,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let named = bound_args.named_keys.iter().any(Option::is_some);
    let arg_array = if named {
        values.assoc_new(bound_args.values.len())?
    } else {
        values.array_new(bound_args.values.len())?
    };
    for (index, value) in bound_args.values.iter().copied().enumerate() {
        let key = match bound_args.named_keys.get(index).and_then(Option::as_deref) {
            Some(name) => values.string(name),
            None => values.int(index as i64),
        };
        let key = match key {
            Ok(key) => key,
            Err(status) => {
                values.release(arg_array)?;
                return Err(status);
            }
        };
        let inserted = if bound_args.named_keys.get(index).is_some_and(Option::is_some) {
            values.array_set(arg_array, key.named(), value)
        } else {
            values.array_set(arg_array, key, value)
        };
        let released = values.release(key);
        if let Err(status) = inserted.and(released) {
            values.release(arg_array)?;
            return Err(status);
        }
    }
    Ok(arg_array)
}

/// Releases current staging owners; native replacement has already consumed each old slot value.
pub(in crate::interpreter) fn cleanup_native_function_ref_args(
    bound_args: &BoundNativeFunctionArgs,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let mut result = Ok(());
    for ref_slot in &bound_args.ref_slots {
        let released = match ref_slot {
            BoundNativeFunctionRefSlot::ManagedMixed { cell, pin, .. } => {
                values.release_native_mixed_reference_cell(*cell, pin.get().cast())
            }
            BoundNativeFunctionRefSlot::RawString { slot, .. } => {
                let words = **slot;
                values.release_raw_string_words(words[0], words[1])
            }
            BoundNativeFunctionRefSlot::OwnedRawWord { slot, .. } => {
                let word = slot[0];
                values.release_raw_heap_word(word)
            }
            BoundNativeFunctionRefSlot::Mixed { slot, .. } => {
                values.release(RuntimeCellHandle::from_raw(**slot))
            }
            BoundNativeFunctionRefSlot::RawWord { .. } | BoundNativeFunctionRefSlot::TaggedScalar { .. } => Ok(()),
        };
        if result.is_ok() { result = released; }
    }
    result
}

/// Writes changed staged native-function by-reference slots back to eval caller targets.
pub(in crate::interpreter) fn write_back_native_function_ref_args(
    bound_args: &BoundNativeFunctionArgs,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let mut result = Ok(());
    for ref_slot in &bound_args.ref_slots {
        let written = write_back_native_function_ref_slot(ref_slot, context, values);
        if result.is_ok() { result = written; }
    }
    result
}

/// Consumes one staging owner, publishing changed values before releasing displaced storage.
fn write_back_native_function_ref_slot(
    ref_slot: &BoundNativeFunctionRefSlot,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    match ref_slot {
        // Native stores already published through the caller's live PHPRef. Only
        // retire staging's cell lease; constructors may have retained another one.
        BoundNativeFunctionRefSlot::ManagedMixed { cell, pin, .. } => values.release_native_mixed_reference_cell(*cell, pin.get().cast()),
        BoundNativeFunctionRefSlot::Mixed {
            original,
            slot,
            target,
        } => {
            let value = RuntimeCellHandle::from_raw(**slot);
            if value == *original {
                return eval_release_value(context, values, value);
            }
            let Some(target) = target else {
                return eval_release_value(context, values, value);
            };
            publish_native_function_ref_value(target, value, context, values)
        }
        BoundNativeFunctionRefSlot::RawWord {
            tag,
            original,
            slot,
            target,
            force_writeback,
        } => {
            let word = slot[0];
            if word == *original && !force_writeback {
                return Ok(());
            }
            let Some(target) = target else {
                return Ok(());
            };
            let value = values.raw_word_value(*tag, word)?;
            publish_native_function_ref_value(target, value, context, values)
        }
        BoundNativeFunctionRefSlot::TaggedScalar { original, slot, target } => {
            let words = **slot;
            if words == *original { return Ok(()); }
            let Some(target) = target else { return Ok(()); };
            let value = match words[1] {
                EVAL_TAG_INT => values.raw_word_value(EVAL_TAG_INT, words[0])?,
                EVAL_TAG_NULL => values.null()?,
                _ => return Err(EvalStatus::RuntimeFatal),
            };
            publish_native_function_ref_value(target, value, context, values)
        }
        BoundNativeFunctionRefSlot::RawString {
            original,
            slot,
            target,
            force_writeback,
        } => {
            let words = **slot;
            let Some(target) = target else {
                return values.release_raw_string_words(words[0], words[1]);
            };
            if words == *original && !force_writeback {
                return values.release_raw_string_words(words[0], words[1]);
            }
            let value = values.raw_string_value(words[0], words[1]);
            let released = values.release_raw_string_words(words[0], words[1]);
            publish_native_function_ref_conversion(target, value, released, context, values)
        }
        BoundNativeFunctionRefSlot::OwnedRawWord {
            original,
            slot,
            target,
        } => {
            let word = slot[0];
            let Some(target) = target else {
                return values.release_raw_heap_word(word);
            };
            if word == *original {
                return values.release_raw_heap_word(word);
            }
            let value = values.raw_heap_word_value(word);
            let released = values.release_raw_heap_word(word);
            publish_native_function_ref_conversion(target, value, released, context, values)
        }
    }
}

/// Discards a fresh box if retiring its raw staging owner failed before publication.
fn publish_native_function_ref_conversion(
    target: &EvalReferenceTarget,
    value: Result<RuntimeCellHandle, EvalStatus>,
    released: Result<(), EvalStatus>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    match (value, released) {
        (Err(status), _) => Err(status),
        (Ok(value), Err(status)) => {
            let _ = eval_release_value(context, values, value);
            Err(status)
        }
        (Ok(value), Ok(())) => publish_native_function_ref_value(target, value, context, values),
    }
}

/// Transfers a staged box to variable storage, or lends it to a retaining container setter.
fn publish_native_function_ref_value(
    target: &EvalReferenceTarget,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if let EvalReferenceTarget::Variable { scope, name } = target {
        let Some(scope) = (unsafe { scope.as_mut() }) else {
            let _ = eval_release_value(context, values, value);
            return Err(EvalStatus::RuntimeFatal);
        };
        let replaced = set_owned_scope_cell(context, scope, name.clone(), value, values)?;
        let mut result = Ok(());
        for replaced in replaced {
            let released = eval_release_value(context, values, replaced);
            if result.is_ok() { result = released; }
        }
        return result;
    }
    let written = write_back_method_ref_target(target, value.borrowed(), context, values);
    let released = eval_release_value(context, values, value);
    written.and(released)
}
