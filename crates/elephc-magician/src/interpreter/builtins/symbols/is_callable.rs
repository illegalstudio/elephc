//! Purpose:
//! Eval registry entry and implementation for `is_callable`.
//!
//! Called from:
//! - `crate::interpreter::builtins::symbols`.
//!
//! Key details:
//! - Direct and dynamic-ref paths preserve `$callable_name` writeback.
//! - Syntax-only callable checks avoid resolving non-object string targets.
//! - A closure is named after its function, as PHP 8.5 does: `{closure:file:line}`, `strlen`
//!   or the declaring class of a method, `A::m`.

eval_builtin! {
    contract: "is_callable",
    area: Symbols,
    direct: Symbols,
    values: Symbols,
}

use super::super::super::*;

/// Evaluates direct `is_callable(...)` calls inside an eval fragment.
pub(in crate::interpreter) fn eval_is_callable_declared_call(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_builtin_is_callable(args, context, scope, values)
}

/// Evaluates materialized `is_callable(...)` arguments.
pub(in crate::interpreter) fn eval_is_callable_declared_values_result(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_is_callable_with_values(evaluated_args, context, values)
}

/// Evaluates `is_callable()` over full eval call metadata so `$callable_name` stays writable.
pub(in crate::interpreter) fn eval_builtin_is_callable_call(
    args: &[EvalCallArg],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_call_arguments(args, context, scope, values, |evaluated_args, context, scope, values| {
        eval_is_callable_call_with_evaluated_args_from_scope(
            &evaluated_args,
            Some(scope),
            context,
            values,
        )
    })
}

/// Evaluates `is_callable()` from already evaluated arguments that may retain ref targets.
pub(in crate::interpreter) fn eval_is_callable_call_with_evaluated_args(
    evaluated_args: &[EvaluatedCallArg],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_is_callable_call_with_evaluated_args_from_scope(evaluated_args, None, context, values)
}

/// Evaluates materialized `is_callable()` args with optional special-class callable scope.
fn eval_is_callable_call_with_evaluated_args_from_scope(
    evaluated_args: &[EvaluatedCallArg],
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let (bound, _) = bind_evaluated_ref_builtin_args(
        &["value", "syntax_only", "callable_name"],
        evaluated_args,
        false,
    )?;
    let value = required_evaluated_ref_arg(&bound, 0)?;
    let syntax_only = optional_evaluated_ref_arg(&bound, 1)
        .map(|arg| values.truthy(arg.value))
        .transpose()?
        .unwrap_or(false);
    let callable_name_target = optional_evaluated_ref_arg(&bound, 2)
        .map(|arg| arg.ref_target.clone().ok_or(EvalStatus::RuntimeFatal))
        .transpose()?;
    eval_is_callable_result(
        value.value,
        syntax_only,
        callable_name_target.as_ref(),
        lexical_scope,
        context,
        values,
    )
}

/// Evaluates by-value dynamic `is_callable()` arguments without `$callable_name` writeback.
pub(in crate::interpreter) fn eval_is_callable_with_values(
    evaluated_args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match evaluated_args {
        [value] => eval_is_callable_result(*value, false, None, None, context, values),
        [value, syntax_only] => {
            let syntax_only = values.truthy(*syntax_only)?;
            eval_is_callable_result(*value, syntax_only, None, None, context, values)
        }
        [value, syntax_only, _callable_name] => {
            let syntax_only = values.truthy(*syntax_only)?;
            eval_is_callable_result(*value, syntax_only, None, None, context, values)
        }
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Evaluates positional `is_callable()` arguments inside an eval fragment.
pub(in crate::interpreter) fn eval_builtin_is_callable(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let args = args.iter().cloned().map(EvalCallArg::positional).collect::<Vec<_>>();
    eval_builtin_is_callable_call(&args, context, scope, values)
}

/// Returns whether one runtime value is callable from the current eval scope.
pub(in crate::interpreter) fn eval_is_callable_value(
    value: RuntimeCellHandle,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Ok((callback, receiver)) =
        eval_callable_for_probe(value, context, lexical_scope, values)
    else {
        return Ok(false);
    };
    let probed = eval_callable_probe_exists(&callback, context, values);
    let released = receiver.map_or(Ok(()), |receiver| values.release(receiver));
    match (probed, released) {
        (Err(status), _) => Err(status),
        (Ok(_), Err(status)) => Err(status),
        (Ok(exists), Ok(())) => Ok(exists),
    }
}

/// Evaluates `is_callable()` and writes PHP's display callable name when requested.
fn eval_is_callable_result(
    value: RuntimeCellHandle,
    syntax_only: bool,
    callable_name_target: Option<&EvalReferenceTarget>,
    lexical_scope: Option<&ElephcEvalScope>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let callable_name = callable_name_target
        .map(|_| eval_callable_display_name(value, context, values))
        .transpose()?;
    let callable = if syntax_only {
        eval_is_callable_syntax_only(value, context, values)?
    } else {
        eval_is_callable_value(value, lexical_scope, context, values)?
    };
    if let Some((target, name)) = callable_name_target.zip(callable_name.as_deref()) {
        let name = values.string(name)?;
        eval_write_direct_ref_target(
            target,
            name,
            context,
            values,
            Some(ScopeCellOwnership::Owned),
        )?;
    }
    values.bool_value(callable)
}

/// Returns PHP's syntax-only callable result without requiring the target to exist.
fn eval_is_callable_syntax_only(
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if values.type_tag(value)? == EVAL_TAG_STRING {
        return Ok(true);
    }
    if values.type_tag(value)? == EVAL_TAG_OBJECT {
        return eval_is_callable_value(value, None, context, values);
    }
    if values.is_array_like(value)? {
        return eval_callable_array_display_name(value, context, values).map(|name| name.is_some());
    }
    Ok(false)
}

/// Builds PHP's `$callable_name` output for one probed callable value.
fn eval_callable_display_name(
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    if values.type_tag(value)? == EVAL_TAG_STRING {
        let bytes = values.string_bytes(value)?;
        return String::from_utf8(bytes).map_err(|_| EvalStatus::RuntimeFatal);
    }
    if values.type_tag(value)? == EVAL_TAG_OBJECT {
        let identity = values.object_identity(value)?;
        if let Some(target) = context.closure_object_target(identity) {
            return eval_closure_target_display_name(target, context, values);
        }
        let class_name = eval_callable_object_class_name(value, context, values)?;
        return Ok(format!("{class_name}::__invoke"));
    }
    if values.is_array_like(value)? {
        return Ok(eval_callable_array_display_name(value, context, values)?
            .unwrap_or_else(|| String::from("Array")));
    }
    let string = values.cast_string(value)?;
    let bytes = values.string_bytes(string);
    values.release(string)?;
    String::from_utf8(bytes?).map_err(|_| EvalStatus::RuntimeFatal)
}

/// Builds PHP's `$callable_name` output for a syntactically valid callable array.
fn eval_callable_array_display_name(
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    if values.array_len(value)? != 2 {
        return Ok(None);
    }
    let receiver = eval_callable_array_element(value, 0, values)?;
    let method = match eval_callable_array_element(value, 1, values) {
        Ok(method) => method,
        Err(status) => {
            values.release(receiver)?;
            return Err(status);
        }
    };
    let name = eval_callable_pair_display_name(receiver, method, context, values);
    let released = [receiver, method].map(|cell| values.release(cell));
    let name = name?;
    released.into_iter().collect::<Result<(), _>>()?;
    Ok(name)
}

/// Returns an owned read of the element of an array under one integer key.
fn eval_callable_array_element(
    array: RuntimeCellHandle,
    key: i64,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = values.int(key)?;
    let element = values.array_get(array, key);
    values.release(key)?;
    element
}

/// Joins a borrowed receiver and method into `Class::method`, or returns `None` when they do
/// not have the types of a callable array's elements.
fn eval_callable_pair_display_name(
    receiver: RuntimeCellHandle,
    method: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    if values.type_tag(method)? != EVAL_TAG_STRING {
        return Ok(None);
    }
    let method =
        String::from_utf8(values.string_bytes(method)?).map_err(|_| EvalStatus::RuntimeFatal)?;
    let receiver_name = match values.type_tag(receiver)? {
        EVAL_TAG_OBJECT => eval_callable_object_class_name(receiver, context, values)?,
        EVAL_TAG_STRING => String::from_utf8(values.string_bytes(receiver)?)
            .map_err(|_| EvalStatus::RuntimeFatal)?,
        _ => return Ok(None),
    };
    Ok(Some(format!("{receiver_name}::{method}")))
}

/// Returns the name PHP gives the function behind a `Closure` object.
fn eval_closure_target_display_name(
    target: &EvalClosureObjectTarget,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    match target {
        EvalClosureObjectTarget::ForeignContext { target, owner } => {
            let Some(owner_context) = (unsafe { owner.context_ptr().as_ref() }) else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_closure_target_display_name(target, owner_context, values)
        }
        EvalClosureObjectTarget::NativeDescriptor { display_name, .. } => Ok(display_name.clone()),
        EvalClosureObjectTarget::Named(name)
        | EvalClosureObjectTarget::BoundNamed { name, .. } => Ok(context.closure(name).map_or_else(
            || name.trim_start_matches('\\').to_string(),
            |closure| eval_closure_display_name(closure.function(), context),
        )),
        EvalClosureObjectTarget::InvokableObject { object } => {
            let class_name = eval_callable_object_class_name(*object, context, values)?;
            eval_method_display_name(&class_name, "__invoke", context, values)
        }
        EvalClosureObjectTarget::ObjectMethod { object, method, .. } => {
            let class_name = eval_callable_object_class_name(*object, context, values)?;
            eval_method_display_name(&class_name, method, context, values)
        }
        EvalClosureObjectTarget::StaticMethod { class_name, method, .. } => {
            eval_method_display_name(class_name, method, context, values)
        }
    }
}

/// Returns `Class::method` with the class that declares the method. A method no class declares
/// is answered by `__call()` or `__callStatic()` and keeps the class it was named on.
fn eval_method_display_name(
    class_name: &str,
    method_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    if let Some((declaring_class, method)) = context.class_method(class_name, method_name) {
        return Ok(format!("{declaring_class}::{}", method.name()));
    }
    let declaring_class =
        eval_aot_method_dispatch_metadata_in_hierarchy(class_name, method_name, context, values)?
            .map_or_else(
                || class_name.trim_start_matches('\\').to_string(),
                |(declaring_class, ..)| declaring_class,
            );
    Ok(format!("{declaring_class}::{method_name}"))
}

/// Returns the PHP-visible class name used when formatting callable object probes.
fn eval_callable_object_class_name(
    object: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let identity = values.object_identity(object)?;
    if context.closure_object_target(identity).is_some() {
        return Ok(String::from("Closure"));
    }
    if let Some(class_name) = context.dynamic_object_class_name(identity) {
        return Ok(class_name);
    }
    runtime_object_class_name(object, values)
}

/// Returns whether a normalized eval callback has an invokable target.
///
/// Exposed beyond `is_callable()` itself for `crate::interpreter::builtins::curl::callbacks`:
/// `curl_setopt()`'s KIND 8 options validate their callable EAGERLY, at setopt time, exactly
/// as php-src and the AOT prelude do (`is_callable($value)` there), and normalization alone
/// does not answer that question — `eval_callable("no_such_function")` happily produces a
/// `Named` callable for a name nothing defines.
pub(in crate::interpreter) fn eval_callable_probe_exists(
    callback: &EvaluatedCallable,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    match callback {
        EvaluatedCallable::ForeignContext { callback, owner } => {
            let Some(owner_context) = (unsafe { owner.context_ptr().as_ref() }) else {
                return Err(EvalStatus::RuntimeFatal);
            };
            eval_callable_probe_exists(callback, owner_context, values)
        }
        EvaluatedCallable::NativeDescriptor { callback, .. } => {
            Ok(values.native_callable_signature(*callback)?.is_some())
        }
        EvaluatedCallable::Named { name, .. } => Ok(context.has_closure(name)
            || generic_function_is_callable(name, context)
            || super::function_exists::eval_function_probe_exists(context, name)),
        EvaluatedCallable::BoundClosure { name, .. } => Ok(context.has_closure(name)
            || generic_function_is_callable(name, context)
            || super::function_exists::eval_function_probe_exists(context, name)),
        EvaluatedCallable::InvokableObject { object } => {
            eval_object_method_callable_probe(*object, "__invoke", context, values)
        }
        EvaluatedCallable::ObjectMethod {
            object,
            method,
            native_class,
            ..
        } => {
            if native_class.is_some() {
                Ok(true)
            } else {
                eval_object_method_callable_probe(*object, method, context, values)
            }
        }
        EvaluatedCallable::StaticMethod {
            class_name,
            method,
            native_class,
            ..
        } => {
            if native_class.is_some() {
                Ok(true)
            } else {
                eval_static_method_callable_probe(class_name, method, context, values)
            }
        }
    }
}

/// Returns whether one object method can be called from the current eval scope.
fn eval_object_method_callable_probe(
    object: RuntimeCellHandle,
    method_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Ok(identity) = values.object_identity(object) else {
        return Ok(false);
    };
    if context.closure_object_target(identity).is_some()
        && method_name.eq_ignore_ascii_case("__invoke")
    {
        return Ok(true);
    }
    let Some(class) = context.dynamic_object_class(identity) else {
        return eval_aot_object_method_callable_probe(object, method_name, context, values);
    };
    if eval_enum_static_builtin_applies(class.name(), method_name, context).is_some() {
        return Ok(true);
    }
    let Some((declaring_class, method)) =
        eval_dynamic_method_for_call(class.name(), method_name, context)
    else {
        if eval_dynamic_class_native_method_callable_probe(
            class.name(),
            method_name,
            context,
            values,
        )? {
            return Ok(true);
        }
        return Ok(eval_instance_magic_method_callable_probe(
            class.name(),
            context,
        ));
    };
    if method.is_abstract() {
        return Ok(false);
    }
    if method_name.eq_ignore_ascii_case("__invoke") {
        return Ok(true);
    }
    Ok(validate_eval_member_access(&declaring_class, method.visibility(), context).is_ok()
        || eval_instance_magic_method_callable_probe(class.name(), context))
}

/// Returns whether one static method can be called from the current eval scope.
fn eval_static_method_callable_probe(
    class_name: &str,
    method_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let class_name = resolve_eval_static_member_class_name(class_name, context)?;
    if eval_enum_static_builtin_applies(&class_name, method_name, context).is_some() {
        return Ok(true);
    }
    if let Some((declaring_class, method)) = context.class_method(&class_name, method_name) {
        if !method.is_static() || method.is_abstract() {
            return Ok(false);
        }
        return Ok(validate_eval_member_access(&declaring_class, method.visibility(), context)
            .is_ok()
            || eval_static_magic_method_callable_probe(&class_name, context));
    }
    if context.has_class(&class_name)
        || context.has_interface(&class_name)
        || context.has_trait(&class_name)
        || context.has_enum(&class_name)
    {
        if eval_static_magic_method_callable_probe(&class_name, context) {
            return Ok(true);
        }
        if let Some(parent) = context.class_native_parent_name(&class_name) {
            return eval_aot_static_method_callable_probe(
                &parent,
                method_name,
                context,
                values,
            );
        }
        return Ok(false);
    }
    eval_aot_static_method_callable_probe(&class_name, method_name, context, values)
}

/// Returns whether a generated/AOT object method can be called from the current eval scope.
fn eval_aot_object_method_callable_probe(
    object: RuntimeCellHandle,
    method_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let class_name = runtime_object_class_name(object, values)?;
    eval_aot_class_method_callable_probe(&class_name, method_name, context, values)
}

/// Returns whether an eval class can call a generated/AOT parent instance method.
fn eval_dynamic_class_native_method_callable_probe(
    class_name: &str,
    method_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some(parent) = context.class_native_parent_name(class_name) else {
        return Ok(false);
    };
    eval_aot_class_method_callable_probe(&parent, method_name, context, values)
}

/// Returns whether one generated/AOT class instance method can be called from eval.
fn eval_aot_class_method_callable_probe(
    class_name: &str,
    method_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some((declaring_class, visibility, _, is_abstract)) =
        eval_aot_method_dispatch_metadata_in_hierarchy(&class_name, method_name, context, values)?
    else {
        return eval_aot_instance_magic_method_callable_probe(&class_name, context, values);
    };
    if is_abstract {
        return Ok(false);
    }
    Ok(validate_eval_member_access(&declaring_class, visibility, context).is_ok()
        || eval_aot_instance_magic_method_callable_probe(&class_name, context, values)?)
}

/// Returns whether a generated/AOT static method can be called from the current eval scope.
fn eval_aot_static_method_callable_probe(
    class_name: &str,
    method_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let Some((declaring_class, visibility, is_static, is_abstract)) =
        eval_aot_method_dispatch_metadata_in_hierarchy(class_name, method_name, context, values)?
    else {
        return eval_aot_static_magic_method_callable_probe(class_name, context, values);
    };
    if !is_static || is_abstract {
        return Ok(false);
    }
    Ok(validate_eval_member_access(&declaring_class, visibility, context).is_ok()
        || eval_aot_static_magic_method_callable_probe(class_name, context, values)?)
}

/// Returns whether a generated/AOT class has a callable instance `__call()` fallback.
fn eval_aot_instance_magic_method_callable_probe(
    class_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    Ok(eval_aot_method_dispatch_metadata_in_hierarchy(class_name, "__call", context, values)?
        .is_some_and(|(_, _, is_static, is_abstract)| !is_static && !is_abstract))
}

/// Returns whether a generated/AOT class has a callable static `__callStatic()` fallback.
fn eval_aot_static_magic_method_callable_probe(
    class_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    Ok(
        eval_aot_method_dispatch_metadata_in_hierarchy(
            class_name,
            "__callStatic",
            context,
            values,
        )?
        .is_some_and(|(_, _, is_static, is_abstract)| is_static && !is_abstract),
    )
}

/// Returns whether an eval class has a callable instance `__call()` fallback.
fn eval_instance_magic_method_callable_probe(
    class_name: &str,
    context: &ElephcEvalContext,
) -> bool {
    context
        .class_method(class_name, "__call")
        .is_some_and(|(_, method)| !method.is_static() && !method.is_abstract())
}

/// Returns whether an eval class has a callable static `__callStatic()` fallback.
fn eval_static_magic_method_callable_probe(class_name: &str, context: &ElephcEvalContext) -> bool {
    context
        .class_method(class_name, "__callStatic")
        .is_some_and(|(_, method)| method.is_static() && !method.is_abstract())
}
