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

thread_local! {
    /// The eval contexts currently inside a call to a registered AOT function, innermost last.
    ///
    /// The generated invoker converts a boxed argument into a `callable` descriptor when the
    /// parameter is typed `callable`/`Closure`, and an interpreted callback that is not a Closure
    /// object (a function name, an array callable) has no owner context of its own. The context
    /// that made the call is the one php would resolve that name in.
    static NATIVE_CALL_CONTEXTS: std::cell::RefCell<Vec<usize>> =
        const { std::cell::RefCell::new(Vec::new()) };
}

/// Returns the eval context of the innermost interpreted call into a registered AOT function.
#[cfg(not(test))]
pub(crate) fn current_native_call_context() -> *mut ElephcEvalContext {
    NATIVE_CALL_CONTEXTS.with(|contexts| {
        contexts
            .borrow()
            .last()
            .map_or(std::ptr::null_mut(), |context| *context as *mut ElephcEvalContext)
    })
}

/// Evaluates a registered AOT function through its descriptor-compatible invoker.
///
/// `name` is the PHP name the call was written with (`{closure}` for an anonymous function). The
/// call is recorded as a live frame while the compiled body runs, so a compiled callee that reads
/// `debug_backtrace()` or builds a throwable sees the interpreted call site that entered it.
pub(in crate::interpreter) fn eval_native_function(
    name: &str,
    function: NativeFunction,
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    caller_scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let modes = CallArgumentModes::for_native_function(&function);
    with_eval_call_arguments_with_modes(args, &modes, context, caller_scope, values, |arguments, context, _, values| {
        let bound = bind_evaluated_native_function_args(&function, arguments, context, values)?;
        if !crate::context::native_call_frames_enabled() {
            return eval_native_function_with_values(function, bound, context, values);
        }
        let frame_args = bound.values.clone();
        let frame = EvalCallFrame::function(name, Some(frame_args), context);
        context.push_call_frame(frame);
        let result = eval_native_function_with_values(function, bound, context, values);
        context.pop_call_frame();
        result
    })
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
        // Copy the hooks and scope pointer before invoking generated code: nested
        // native/eval calls may reenter the context. Synchronize before observing
        // the native result or performing reference writeback, including errors.
        let global_sync = context.native_global_sync.zip(context.global_scope_ptr());
        if let Some((hooks, scope)) = global_sync {
            unsafe { (hooks.eval_to_native)(scope) };
        }
        NATIVE_CALL_CONTEXTS.with(|contexts| {
            contexts
                .borrow_mut()
                .push(context as *mut ElephcEvalContext as usize)
        });
        crate::runtime_hooks::publish_native_call_site(context);
        let result = unsafe { function.call(arg_array.borrowed()) };
        NATIVE_CALL_CONTEXTS.with(|contexts| {
            contexts.borrow_mut().pop();
        });
        if let Some((hooks, scope)) = global_sync {
            unsafe { (hooks.native_to_eval)(scope) };
        }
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
        let inserted = values.array_set(arg_array, key, value);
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
            let value = raw_slot_word_value(*tag, word, values)?;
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
        // `set_owned_scope_cell` consumes `value` on a rejection (typed alias contracts), so only
        // a missing activation leaves the release to this function.
        let Some(scope) = (unsafe { scope.live_mut() }) else {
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
