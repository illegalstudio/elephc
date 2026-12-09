//! Purpose:
//! Shared callback/callable type-checking library for the callables builtin family.
//! Holds the per-builtin `pub(crate)` check functions (`check_call_user_func`,
//! `check_call_user_func_array`, their `forward_static_call*` twins, `check_function_exists`,
//! `check_preg_replace_callback_first_class_call`)
//! relocated out of the old `check_builtin` dispatcher, plus the shared callback-validation helpers
//! (`check_callback_builtin_call`, contextual array-argument builders, etc.) reused across
//! the array and spl builtin checkers.
//!
//! Called from:
//! - The callables registry homes under `src/builtins/callables/` (via the `pub(crate) use`
//!   re-exports in `crate::types::checker::builtins`).
//! - Array/spl builtin checkers and first-class-callable inference in `crate::types::checker::inference`.
//!
//! Key details:
//! - Signatures, callable aliases, optimizer effects, and codegen builtin dispatch must remain in lockstep.

use crate::errors::CompileError;
use crate::names::{php_symbol_key, Name};
use crate::parser::ast::{CallableTarget, Expr, ExprKind, StaticReceiver};
use crate::types::call_args;
use crate::types::checker::type_compat::unions::normalize_union_members;
use crate::types::{FunctionSig, PhpType, TypeEnv};

use super::canonical_builtin_function_name;
use super::super::Checker;

mod preg_replace_callback;

#[cfg(test)]
mod tests;

type BuiltinResult = Result<Option<PhpType>, CompileError>;

/// Type-checks a first-class `preg_replace_callback(...)` invocation with callback context.
pub(crate) fn check_preg_replace_callback_first_class_call(
    checker: &mut Checker,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    preg_replace_callback::check(checker, args, span, env)?
        .ok_or_else(|| CompileError::new(span, "preg_replace_callback() is not available"))
}

/// Returns whether a `preg_*` replacement operand of this static type may be an ARRAY at run time.
///
/// The native runtime replaces one pattern in one string, so a call with such an operand goes to
/// `crate::preg_array_prelude` instead, and the checker types it `mixed`: that is the signal
/// `ir_lower::expr::compat_preludes` redirects on, so the two cannot disagree about a call.
pub(crate) fn preg_operand_may_be_array(ty: &PhpType) -> bool {
    matches!(
        ty,
        PhpType::Array(_)
            | PhpType::AssocArray { .. }
            | PhpType::Mixed
            | PhpType::Union(_)
            | PhpType::Iterable
    )
}

/// Specializes a user callback variadic parameter when runtime associative arrays can
/// provide named arguments through `call_user_func_array()`.
pub(super) fn specialize_dynamic_assoc_variadic_user_callback(
    checker: &mut Checker,
    name: &str,
    sig: &FunctionSig,
) -> Result<(), CompileError> {
    if sig.variadic.is_none() {
        return Ok(());
    }
    let Some(decl) = checker.fn_decls.get(name).cloned() else {
        return Ok(());
    };
    let mut param_types = sig.params.clone();
    if let Some((_, variadic_ty)) = param_types.last_mut() {
        *variadic_ty = PhpType::Iterable;
    }
    checker.resolve_function_signature(name, &decl, param_types)?;
    Ok(())
}

/// Validates call user func array dynamic arg array and returns a compile error, naming the
/// builtin `name`, when it is unsupported.
fn validate_call_user_func_array_dynamic_arg_array(
    checker: &mut Checker,
    name: &str,
    _sig: &crate::types::FunctionSig,
    arg_array: &Expr,
    _span: crate::span::Span,
    env: &TypeEnv,
) -> Result<(), CompileError> {
    let arg_array_ty = checker.infer_type(arg_array, env)?;
    if !call_user_func_array_arg_container_is_supported(&arg_array_ty) {
        return Err(CompileError::new(
            arg_array.span,
            &format!("{name}() second argument must be an array"),
        ));
    }
    Ok(())
}

/// Returns true when `call_user_func_array()` can validate the argument container statically or at runtime.
fn call_user_func_array_arg_container_is_supported(arg_array_ty: &PhpType) -> bool {
    matches!(
        arg_array_ty.codegen_repr(),
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed
    )
}

/// Returns true when `call_user_func_array()` must defer argument-shape checks to runtime.
fn call_user_func_array_arg_container_is_runtime_opaque(arg_array_ty: &PhpType) -> bool {
    matches!(arg_array_ty.codegen_repr(), PhpType::Mixed)
}

/// Returns true when an array type can be a PHP callable array selected at runtime.
pub(crate) fn runtime_callable_array_type(ty: &PhpType) -> bool {
    match ty.codegen_repr() {
        PhpType::Array(elem_ty) => matches!(elem_ty.codegen_repr(), PhpType::Mixed | PhpType::Str),
        _ => false,
    }
}

/// Provides the Specialize dynamic assoc variadic first class callback helper used by the callables module.
fn specialize_dynamic_assoc_variadic_first_class_callback(
    checker: &mut Checker,
    target: &CallableTarget,
    sig: &FunctionSig,
    arg_array_ty: &PhpType,
) -> Result<(), CompileError> {
    if !matches!(arg_array_ty, PhpType::AssocArray { .. }) || sig.variadic.is_none() {
        return Ok(());
    }
    if let CallableTarget::Function(name) = target {
        specialize_dynamic_assoc_variadic_user_callback(checker, name.as_str(), sig)?;
    }
    Ok(())
}

/// Returns the element type carried by an array/associative-array type.
///
/// A boxed receiver yields `Mixed` elements so callback validation can preserve the
/// declaration as the only available contract. Other non-array types retain the historical
/// `Int` fallback; callers that require arrays diagnose the invalid container separately.
pub(crate) fn array_element_type(arr_ty: &PhpType) -> PhpType {
    match arr_ty {
        PhpType::Array(elem_ty) => (**elem_ty).clone(),
        PhpType::AssocArray { value, .. } => (**value).clone(),
        // An object (`array_walk()` walks its properties) or an `iterable` carries no static
        // element type: the callback declaration is the only contract.
        PhpType::Mixed | PhpType::Union(_) | PhpType::Object(_) | PhpType::Iterable => PhpType::Mixed,
        _ => PhpType::Int,
    }
}

/// Returns the array key type carried by an array/associative-array type.
///
/// Indexed arrays are integer-keyed; an associative array reports its declared key type.
/// A boxed receiver yields `Mixed` keys so callback validation keeps the declaration as
/// the only available contract. Other non-array types retain the `Int` fallback, matching
/// [`array_element_type`]; callers that require arrays diagnose the container separately.
pub(crate) fn array_key_type(arr_ty: &PhpType) -> PhpType {
    match arr_ty {
        PhpType::Array(_) => PhpType::Int,
        PhpType::AssocArray { key, .. } => (**key).clone(),
        PhpType::Mixed | PhpType::Union(_) | PhpType::Object(_) | PhpType::Iterable => PhpType::Mixed,
        _ => PhpType::Int,
    }
}

/// Returns the `(value, key)` types `array_walk_recursive()` hands its callback: the LEAVES.
///
/// php never passes a nested array to the callback -- it descends into it -- so the direct
/// element type is wrong for any nested container. Checking a named callback against it made
/// `array_walk_recursive(['g' => ['a' => 1]], 'f')` contradict `array_walk([1], 'f')` in the same
/// program: the first bound `f`'s parameter to an array, the second to an int. Keys of a nested
/// walk come from several arrays at once, so they are `Mixed`.
pub(crate) fn array_walk_recursive_leaf_types(arr_ty: &PhpType) -> (PhpType, PhpType) {
    let element = array_element_type(arr_ty);
    if matches!(element, PhpType::Array(_) | PhpType::AssocArray { .. }) {
        let (leaf, _) = array_walk_recursive_leaf_types(&element);
        return (leaf, PhpType::Mixed);
    }
    (element, array_key_type(arr_ty))
}

/// Returns the argument positions whose callback operand is type-checked *contextually* by
/// the builtin's own `check` hook, with parameter types derived from the array element/key.
///
/// Every eager pre-inference pass must skip these positions. Inferring the closure there
/// first would check its body once with the unhinted `Int`/`Mixed` parameter fallback and
/// reject valid code — e.g. `array_filter($strings, fn($v) => strlen($v) > 5)` would fail
/// with "strlen() argument must be string" before the hook ever supplied the `Str` hint.
///
/// The table mirrors the `check_array_callback_builtin_call` / `check_callback_builtin_call`
/// call sites in `src/builtins/array/` plus `preg_replace_callback`, whose contextual
/// signature lives in `callables::preg_replace_callback`.
pub(crate) fn contextual_callback_arg_positions(builtin_name: &str) -> &'static [usize] {
    match crate::names::php_symbol_key(builtin_name.trim_start_matches('\\')).as_str() {
        "array_map" => &[0],
        "array_all" | "array_any" | "array_filter" | "array_find" | "array_find_key"
        | "array_reduce"
        | "array_walk" | "array_walk_recursive" | "preg_replace_callback" | "uasort"
        | "uksort" | "usort" | "mb_ereg_replace_callback" => &[1],
        "array_udiff" | "array_uintersect" | "array_diff_ukey" | "array_intersect_ukey"
        | "array_diff_uassoc" | "array_intersect_uassoc" | "array_udiff_assoc"
        | "array_uintersect_assoc" => &[2],
        "array_udiff_uassoc" | "array_uintersect_uassoc" => &[2, 3],
        // The xml handler setters type an unannotated handler closure from the SAX event it
        // receives (`crate::builtins::xml::handler_setters`); `xml_set_element_handler()`
        // takes the start and end handlers, the other eight take one handler.
        "xml_set_element_handler" => &[1, 2],
        "xml_set_character_data_handler"
        | "xml_set_processing_instruction_handler"
        | "xml_set_default_handler"
        | "xml_set_unparsed_entity_decl_handler"
        | "xml_set_notation_decl_handler"
        | "xml_set_external_entity_ref_handler"
        | "xml_set_start_namespace_decl_handler"
        | "xml_set_end_namespace_decl_handler" => &[1],
        _ => &[],
    }
}

/// Prefix for synthetic callback arguments; PHP identifiers cannot begin with a digit.
const CALLBACK_ARG_PLACEHOLDER_PREFIX: &str = "0__elephc_callback_arg";

/// Identifies checker-owned callback arguments whose environment entries are always present.
pub(in crate::types::checker) fn is_callback_argument_placeholder(name: &str) -> bool {
    name.starts_with(CALLBACK_ARG_PLACEHOLDER_PREFIX)
}

/// Reports whether a callback argument stands for an array slot whose type is statically opaque.
///
/// `callback_dummy_arg_for_type` binds an opaque `Mixed`/`Never` slot (the carry of
/// `array_reduce`, the elements of a boxed array) to a bottom-typed placeholder, and a walk across
/// such a placeholder refuses bodies the runtime value satisfies (`$carry + $item`). Errors of
/// that walk prove nothing, so a callback check neither reports them nor walks a marked failed
/// body again from such arguments (`Checker::rewalk_marked_callable_target`).
pub(in crate::types::checker) fn callback_args_have_opaque_placeholder(
    args: &[Expr],
    env: &TypeEnv,
) -> bool {
    args.iter().any(|arg| {
        matches!(
            &arg.kind,
            ExprKind::Variable(name)
                if is_callback_argument_placeholder(name)
                    && matches!(env.get(name), Some(PhpType::Mixed | PhpType::Never))
        )
    })
}

/// Returns the contextual closure-parameter type for one callback argument.
///
/// `Mixed` and `Never` mean the array element is statically opaque, so an unannotated
/// closure parameter remains `Mixed`; explicit declarations are preserved by closure inference.
fn contextual_callback_param_type(ty: &PhpType) -> PhpType {
    if matches!(ty, PhpType::Mixed | PhpType::Never) {
        PhpType::Mixed
    } else {
        ty.clone()
    }
}

/// Builds one checker-only callback argument and records non-literal types in `env`.
///
/// Opaque `Mixed`/`Never` elements use the bottom type so a declared callback contract is
/// not rejected against information the array type does not contain. Known compound types
/// retain their real type and therefore still receive normal compatibility validation.
pub(crate) fn callback_dummy_arg_for_type(
    ty: &PhpType,
    index: usize,
    span: crate::span::Span,
    env: &mut TypeEnv,
) -> Expr {
    // Always a BINDING, never a literal. The engine passes an array SLOT, so a callback may
    // declare the parameter by reference -- `array_walk($a, static function (&$v) { $v *= 2; })`
    // is the ordinary spelling and the whole point of the builtin -- and a literal is not an
    // l-value, so the by-reference argument check refused it with
    // `array_walk() callback parameter $v must be passed a variable` for every scalar element
    // type. php 8.5.10 prints `2,4,6`. A placeholder typed `ty` says everything the literal said.
    let name = format!("{}_{}", CALLBACK_ARG_PLACEHOLDER_PREFIX, index);
    let binding_ty = if matches!(ty, PhpType::Mixed | PhpType::Never) {
        PhpType::Never
    } else {
        ty.clone()
    };
    env.insert(name.clone(), binding_ty);
    Expr::new(ExprKind::Variable(name), span)
}

/// Validates an array-callback builtin using real element types or opaque argument slots.
///
/// Closure literals are first checked with contextual parameter hints, then invoked against
/// checker-only arguments. Known element types remain strict; `Mixed`/`Never` elements defer
/// the element-to-declaration comparison without weakening global type compatibility.
pub(crate) fn check_array_callback_builtin_call(
    checker: &mut Checker,
    callback: &Expr,
    callback_arg_types: &[PhpType],
    span: crate::span::Span,
    env: &TypeEnv,
    label: &str,
) -> Result<PhpType, CompileError> {
    checker.with_internal_callback_binding(|checker| {
        check_array_callback_builtin_call_in_engine_frame(
            checker,
            callback,
            callback_arg_types,
            span,
            env,
            label,
            false,
        )
    })
}

/// Validates a walk callback, exposing boxed declared-array values as writable Mixed storage.
pub(crate) fn check_array_walk_callback_builtin_call(
    checker: &mut Checker,
    callback: &Expr,
    arr_ty: &PhpType,
    extra_arg: Option<PhpType>,
    recursive: bool,
    span: crate::span::Span,
    env: &TypeEnv,
    label: &str,
) -> Result<PhpType, CompileError> {
    let mut callback_arg_types =
        array_walk_callback_arg_types(checker, arr_ty, callback, extra_arg.clone(), recursive, env);
    // An invokable object declares its arity through `__invoke`: `array_walk($a, $this->walker)`
    // hands it the key like any callback that takes two parameters.
    if callback_arg_types.len() == 1 && extra_arg.is_none() {
        if let Ok(callback_ty) = checker.infer_type(callback, env) {
            let accepts_key = checker
                .invokable_class_for_type(&callback_ty)
                .and_then(|class| checker.classes.get(&class))
                .and_then(|info| info.methods.get("__invoke"))
                .is_some_and(callback_signature_accepts_walk_key);
            if accepts_key {
                let key_ty = if recursive {
                    array_walk_recursive_leaf_types(arr_ty).1
                } else {
                    array_key_type(arr_ty)
                };
                callback_arg_types.push(key_ty);
            }
        }
    }
    let writable_mixed_value = arr_ty.is_php_array();
    checker.with_internal_callback_binding(|checker| {
        check_array_callback_builtin_call_in_engine_frame(
            checker,
            callback,
            &callback_arg_types,
            span,
            env,
            label,
            writable_mixed_value,
        )
    })
}

/// Type-checks an array-callback builtin's callback after the caller's `strict_types` setting
/// has been suspended, matching the coercive frame PHP's engine invokes such callbacks from.
fn check_array_callback_builtin_call_in_engine_frame(
    checker: &mut Checker,
    callback: &Expr,
    callback_arg_types: &[PhpType],
    span: crate::span::Span,
    env: &TypeEnv,
    label: &str,
    writable_mixed_value: bool,
) -> Result<PhpType, CompileError> {
    let mut callback_env = env.clone();
    let first_param_by_ref = callback_first_param_is_by_ref(checker, callback, env);
    let callback_args = callback_arg_types
        .iter()
        .enumerate()
        .map(|(index, ty)| {
            if index == 0 && first_param_by_ref {
                // A by-reference parameter rejects the integer/string literals used for
                // by-value probes, and an untyped `&$value` needs mixed storage.
                writable_mixed_callback_dummy_arg(index, span, &mut callback_env)
            } else if index == 0
                && writable_mixed_value
                && *ty == PhpType::Mixed
            {
                writable_mixed_callback_dummy_arg(index, span, &mut callback_env)
            } else {
                callback_dummy_arg_for_type(ty, index, span, &mut callback_env)
            }
        })
        .collect::<Vec<_>>();

    if let ExprKind::Closure {
        params,
        variadic,
        variadic_by_ref,
        variadic_type,
        return_type,
        body,
        captures,
        capture_refs,
        by_ref_return,
        is_arrow,
        ..
    } = &callback.kind
    {
        let captures = &crate::types::checker::callables::closure_captures_for_check(
            *is_arrow, captures, capture_refs, env,
        );
        let param_hints = callback_arg_types
            .iter()
            .map(contextual_callback_param_type)
            .collect::<Vec<_>>();
        checker.infer_closure_type_with_param_hints(
            params,
            variadic,
            *variadic_by_ref,
            variadic_type,
            return_type,
            body,
            captures,
            capture_refs,
            callback,
            env,
            &param_hints,
        )?;
        let sig = checker.resolve_closure_signature_with_param_hints(
            params,
            variadic,
            *variadic_by_ref,
            variadic_type,
            return_type,
            body,
            captures,
            capture_refs,
            *by_ref_return,
            callback.span,
            env,
            &param_hints,
        )?;
        checker.closure_param_hints.insert(
            callback.span,
            sig.params.iter().map(|param| param.1.clone()).collect(),
        );
        let checked_args = if sig.variadic.is_none() && callback_args.len() > sig.params.len() {
            &callback_args[..sig.params.len()]
        } else {
            callback_args.as_slice()
        };
        return checker.check_known_callable_call(
            &sig,
            checked_args,
            span,
            &callback_env,
            label,
        );
    }

    check_callback_builtin_call(
        checker,
        callback,
        &callback_args,
        span,
        &callback_env,
        label,
    )
}

/// Builds an addressable boxed Mixed slot for a walk callback's writable value parameter.
fn writable_mixed_callback_dummy_arg(
    index: usize,
    span: crate::span::Span,
    env: &mut TypeEnv,
) -> Expr {
    let name = format!("{}_writable_{}", CALLBACK_ARG_PLACEHOLDER_PREFIX, index);
    env.insert(name.clone(), PhpType::Mixed);
    Expr::new(ExprKind::Variable(name), span)
}

/// Checks object or array callable call and reports a compile error when it is invalid.
fn check_object_or_array_callable_call(
    checker: &mut Checker,
    callback: &Expr,
    callback_args: &[Expr],
    _span: crate::span::Span,
    env: &TypeEnv,
    allow_by_ref_spread: bool,
    allow_runtime_callable_array: bool,
    descriptor_traversable_spread: bool,
) -> Result<Option<PhpType>, CompileError> {
    if let ExprKind::Variable(var_name) = &callback.kind {
        if let Some(target) = checker.callable_array_targets.get(var_name).cloned() {
            if descriptor_traversable_spread {
                return check_descriptor_callable_target_call(
                    checker,
                    &target,
                    callback_args,
                    callback,
                    env,
                )
                .map(Some);
            }
            return check_callable_target_call(
                checker,
                &target,
                callback_args,
                callback,
                env,
                allow_by_ref_spread,
            )
                .map(Some);
        }
    }

    if let Some(cases_ty) = unresolved_cases_callable_return(
        checker,
        callback,
        callback_args,
        env,
    )? {
        return Ok(Some(cases_ty));
    }

    let callback_ty = checker.infer_type(callback, env)?;
    if descriptor_traversable_spread {
        if let Some(target) = resolve_literal_callable_target(checker, callback, env)? {
            return check_descriptor_callable_target_call(
                checker,
                &target,
                callback_args,
                callback,
                env,
            )
            .map(Some);
        }
    }
    if runtime_callable_array_type(&callback_ty) {
        if !allow_runtime_callable_array && !literal_callable_array_is_unreachable(checker, callback, env) {
            return Err(CompileError::new(
                callback.span,
                "callback runtime does not yet support dynamically selected callable arrays",
            ));
        }
        // The `[$receiver, $method]` pair is only known at runtime, so no signature governs the
        // callback arguments — alias them conservatively (see
        // `Checker::record_unresolved_callee_argument_aliases`). This is the shape `$cls::m($a)`
        // and `$obj->$m($a)` desugar to.
        checker.record_unresolved_callee_argument_aliases(callback_args);
        for arg in callback_args {
            if descriptor_traversable_spread {
                checker.infer_descriptor_call_arg_type(arg, env)?;
            } else {
                checker.infer_type(arg, env)?;
            }
        }
        return Ok(Some(PhpType::Mixed));
    }
    if let Some(class_name) = checker.invokable_class_for_type(&callback_ty) {
        if checker
            .classes
            .get(&class_name)
            .is_some_and(|class_info| class_info.methods.contains_key("__invoke"))
        {
            if descriptor_traversable_spread {
                let target = CallableTarget::Method {
                    object: Box::new(callback.clone()),
                    method: "__invoke".to_string(),
                };
                return check_descriptor_callable_target_call(
                    checker,
                    &target,
                    callback_args,
                    callback,
                    env,
                )
                .map(Some);
            }
            return if allow_by_ref_spread {
                checker.infer_method_call_on_class_type_allowing_by_ref_spread(
                    &class_name,
                    "__invoke",
                    callback_args,
                    callback,
                    env,
                )
            } else {
                checker.infer_method_call_on_class_type(
                    &class_name,
                    "__invoke",
                    callback_args,
                    callback,
                    env,
                )
            }
            .map(Some);
        }
    }

    let Some((receiver, method)) = callable_array_parts(callback) else {
        return Ok(None);
    };
    if let Some(receiver) = static_callable_receiver(checker, receiver, callback.span)? {
        if descriptor_traversable_spread {
            let target = CallableTarget::StaticMethod {
                receiver,
                method: method.to_string(),
            };
            return check_descriptor_callable_target_call(
                checker,
                &target,
                callback_args,
                callback,
                env,
            )
            .map(Some);
        }
        return if allow_by_ref_spread {
            checker.infer_static_method_call_type_allowing_by_ref_spread(
                &receiver,
                method,
                callback_args,
                callback,
                env,
            )
        } else {
            checker.infer_static_method_call_type(&receiver, method, callback_args, callback, env)
        }
        .map(Some);
    }
    let receiver_ty = checker.infer_type(receiver, env)?;
    let Some(class_name) = checker.invokable_class_for_type(&receiver_ty) else {
        return Ok(None);
    };
    if descriptor_traversable_spread {
        let target = CallableTarget::Method {
            object: Box::new(receiver.clone()),
            method: method.to_string(),
        };
        return check_descriptor_callable_target_call(
            checker,
            &target,
            callback_args,
            callback,
            env,
        )
        .map(Some);
    }
    if allow_by_ref_spread {
        checker
            .infer_method_call_on_class_type_allowing_by_ref_spread(
                &class_name,
                method,
                callback_args,
                callback,
                env,
            )
            .map(Some)
    } else {
        checker
            .infer_method_call_on_class_type(&class_name, method, callback_args, callback, env)
            .map(Some)
    }
}

/// Validates a resolved callback through the descriptor invoker's spread policy.
fn check_descriptor_callable_target_call(
    checker: &mut Checker,
    target: &CallableTarget,
    callback_args: &[Expr],
    callback: &Expr,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    let sig = checker.resolve_first_class_callable_sig(target, callback.span, env)?;
    checker.check_known_callable_call_by_value(
        &sig,
        callback_args,
        callback.span,
        env,
        "call_user_func() callback",
    )
}

/// Whether the literal `[$object, 'method']` names an instance method of a known class that the
/// class being checked cannot reach, and that the class has no `__call()` to take over.
///
/// php accepts such a callback at compile time and the builtin throws a `TypeError` when it
/// runs, so the dynamic-callable-array refusal below must not turn it into a compile error: the
/// lowering replaces the call by that throw.
fn literal_callable_array_is_unreachable(checker: &mut Checker, callback: &Expr, env: &TypeEnv) -> bool {
    let Some((receiver, method)) = callable_array_parts(callback) else {
        return false;
    };
    let Ok(receiver_ty) = checker.infer_type(receiver, env) else {
        return false;
    };
    let Some(class_name) = checker.invokable_class_for_type(&receiver_ty) else {
        return false;
    };
    checker.instance_callable_method_unreachable(&class_name, method)
        && !checker
            .classes
            .get(&class_name)
            .is_some_and(|class_info| class_info.methods.contains_key("__call"))
}

/// Resolves a literal two-element callable array before the runtime-array fallback.
fn resolve_literal_callable_target(
    checker: &mut Checker,
    callback: &Expr,
    env: &TypeEnv,
) -> Result<Option<CallableTarget>, CompileError> {
    let Some((receiver, method)) = callable_array_parts(callback) else {
        return Ok(None);
    };
    if let Some(receiver) = static_callable_receiver(checker, receiver, callback.span)? {
        return Ok(Some(CallableTarget::StaticMethod {
            receiver,
            method: method.to_string(),
        }));
    }
    let receiver_ty = checker.infer_type(receiver, env)?;
    let Some(class_name) = checker.invokable_class_for_type(&receiver_ty) else {
        return Ok(None);
    };
    // An unreachable method is a runtime `TypeError` (or a `__call()`), not a binding.
    if checker.instance_callable_method_unreachable(&class_name, method) {
        return Ok(None);
    }
    Ok(Some(CallableTarget::Method {
        object: Box::new(receiver.clone()),
        method: method.to_string(),
    }))
}

/// Resolves a receiver-bound callable return type when argument details are runtime-only.
fn infer_object_or_array_callable_runtime_return(
    checker: &mut Checker,
    callback: &Expr,
    env: &TypeEnv,
) -> Result<Option<PhpType>, CompileError> {
    if let ExprKind::Variable(var_name) = &callback.kind {
        if let Some(target) = checker.callable_array_targets.get(var_name).cloned() {
            return infer_callable_target_runtime_return(checker, &target, callback, env)
                .map(Some);
        }
    }

    if let Some(cases_ty) = unresolved_cases_callable_return(checker, callback, &[], env)? {
        return Ok(Some(cases_ty));
    }

    let callback_ty = checker.infer_type(callback, env)?;
    if let Some(class_name) = checker.invokable_class_for_type(&callback_ty) {
        if checker
            .classes
            .get(&class_name)
            .is_some_and(|class_info| class_info.methods.contains_key("__invoke"))
        {
            return infer_instance_method_callable_runtime_return(
                checker,
                &class_name,
                "__invoke",
                callback,
            )
            .map(Some);
        }
    }

    let Some((receiver, method)) = callable_array_parts(callback) else {
        return Ok(None);
    };
    if let Some(receiver) = static_callable_receiver(checker, receiver, callback.span)? {
        return infer_static_method_callable_runtime_return(checker, &receiver, method, callback)
            .map(Some);
    }
    let receiver_ty = checker.infer_type(receiver, env)?;
    let Some(class_name) = checker.invokable_class_for_type(&receiver_ty) else {
        return Ok(None);
    };
    infer_instance_method_callable_runtime_return(checker, &class_name, method, callback).map(Some)
}

/// Resolves a stored callable target's return type without static argument materialization.
fn infer_callable_target_runtime_return(
    checker: &mut Checker,
    target: &CallableTarget,
    callback: &Expr,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    match target {
        CallableTarget::Method { object, method } => {
            let receiver_ty = checker.infer_type(object, env)?;
            let Some(class_name) = checker.invokable_class_for_type(&receiver_ty) else {
                return Err(CompileError::new(
                    callback.span,
                    "callable array receiver must be an object",
                ));
            };
            infer_instance_method_callable_runtime_return(checker, &class_name, method, callback)
        }
        CallableTarget::StaticMethod { receiver, method } => {
            infer_static_method_callable_runtime_return(checker, receiver, method, callback)
        }
        CallableTarget::Function(name) => checker
            .functions
            .get(name.as_str())
            .cloned()
            .or_else(|| crate::types::first_class_callable_builtin_sig(name.as_str()))
            .or_else(|| {
                crate::types::first_class_callable_builtin_sig(&php_symbol_key(name.as_str()))
            })
            .map(|sig| sig.return_type)
            .ok_or_else(|| {
                CompileError::new(
                    callback.span,
                    &format!("Undefined function: {}", name.as_str()),
                )
            }),
    }
}

/// Resolves an instance-method callable return type without checking runtime-only arguments.
fn infer_instance_method_callable_runtime_return(
    checker: &Checker,
    class_name: &str,
    method: &str,
    callback: &Expr,
) -> Result<PhpType, CompileError> {
    let method_key = php_symbol_key(method);
    let Some(class_info) = checker.classes.get(class_name) else {
        return Err(CompileError::new(
            callback.span,
            &format!("Undefined class: {}", class_name),
        ));
    };
    if let Some(sig) = class_info.methods.get(&method_key) {
        if let Some(visibility) = class_info.method_visibilities.get(&method_key) {
            let declaring_class = class_info
                .method_declaring_classes
                .get(&method_key)
                .map(String::as_str)
                .unwrap_or(class_name);
            if !checker.can_access_member(declaring_class, visibility) {
                return Err(CompileError::new(
                    callback.span,
                    &format!(
                        "Cannot access {} method: {}::{}",
                        Checker::visibility_label(visibility),
                        class_name,
                        method
                    ),
                ));
            }
        }
        let declared_flags = Checker::declared_method_param_flags(class_info, &method_key, false);
        let effective_sig = Checker::callable_sig_for_declared_params(sig, &declared_flags);
        return Ok(effective_sig.return_type);
    }
    if let Some(sig) = class_info.methods.get("__call") {
        let declared_flags = Checker::declared_method_param_flags(class_info, "__call", false);
        let effective_sig = Checker::callable_sig_for_declared_params(sig, &declared_flags);
        return Ok(effective_sig.return_type);
    }
    Err(CompileError::new(
        callback.span,
        &format!("Undefined method: {}::{}", class_name, method),
    ))
}

/// Resolves a static-method callable return type without checking runtime-only arguments.
fn infer_static_method_callable_runtime_return(
    checker: &Checker,
    receiver: &StaticReceiver,
    method: &str,
    callback: &Expr,
) -> Result<PhpType, CompileError> {
    let class_name = resolve_static_receiver_class(checker, receiver, callback.span)?;
    let Some(class_info) = checker.classes.get(&class_name) else {
        return Err(CompileError::new(
            callback.span,
            &format!("Undefined class: {}", class_name),
        ));
    };
    let sig = class_info.static_methods.get(method).ok_or_else(|| {
        if class_info.methods.contains_key(method) {
            CompileError::new(
                callback.span,
                &format!("Cannot call instance method statically: {}::{}", class_name, method),
            )
        } else {
            CompileError::new(
                callback.span,
                &format!("Undefined method: {}::{}", class_name, method),
            )
        }
    })?;
    if let Some(visibility) = class_info.static_method_visibilities.get(method) {
        let declaring_class = class_info
            .static_method_declaring_classes
            .get(method)
            .map(String::as_str)
            .unwrap_or(class_name.as_str());
        if !checker.can_access_member(declaring_class, visibility) {
            return Err(CompileError::new(
                callback.span,
                &format!(
                    "Cannot access {} method: {}::{}",
                    Checker::visibility_label(visibility),
                    class_name,
                    method
                ),
            ));
        }
    }
    let declared_flags = Checker::declared_method_param_flags(class_info, method, true);
    let effective_sig = Checker::callable_sig_for_declared_params(sig, &declared_flags);
    Ok(effective_sig.return_type)
}

/// Checks callable target call and reports a compile error when it is invalid.
fn check_callable_target_call(
    checker: &mut Checker,
    target: &CallableTarget,
    callback_args: &[Expr],
    callback: &Expr,
    env: &TypeEnv,
    allow_by_ref_spread: bool,
) -> Result<PhpType, CompileError> {
    match target {
        CallableTarget::Method { object, method } => {
            let receiver_ty = checker.infer_type(object, env)?;
            let Some(class_name) = checker.invokable_class_for_type(&receiver_ty) else {
                return Err(CompileError::new(
                    callback.span,
                    "callable array receiver must be an object",
                ));
            };
            if allow_by_ref_spread {
                checker.infer_method_call_on_class_type_allowing_by_ref_spread(
                    &class_name,
                    method,
                    callback_args,
                    callback,
                    env,
                )
            } else {
                checker.infer_method_call_on_class_type(
                    &class_name,
                    method,
                    callback_args,
                    callback,
                    env,
                )
            }
        }
        CallableTarget::StaticMethod { receiver, method } => {
            if allow_by_ref_spread {
                checker.infer_static_method_call_type_allowing_by_ref_spread(
                    receiver,
                    method,
                    callback_args,
                    callback,
                    env,
                )
            } else {
                checker.infer_static_method_call_type(receiver, method, callback_args, callback, env)
            }
        }
        CallableTarget::Function(name) => {
            checker.check_function_call(name.as_str(), callback_args, callback.span, env)
        }
    }
}

/// Provides the Callable array parts helper used by the callables module.
fn callable_array_parts(callback: &Expr) -> Option<(&Expr, &str)> {
    let elems = match &callback.kind {
        ExprKind::ArrayLiteral(elems) => elems,
        _ => return None,
    };
    if elems.len() != 2 {
        return None;
    }
    let ExprKind::StringLiteral(method) = &elems[1].kind else {
        return None;
    };
    Some((&elems[0], method.as_str()))
}

/// Infers `array<mixed>` for an unresolved dynamic class-name call to the standard `cases()`
/// method while leaving every other unresolved static call gradual.
///
/// The receiver must not resolve to a known static class or an invokable object. Extra arguments
/// are still inferred so their diagnostics and side effects remain visible to the checker.
fn unresolved_cases_callable_return(
    checker: &mut Checker,
    callback: &Expr,
    callback_args: &[Expr],
    env: &TypeEnv,
) -> Result<Option<PhpType>, CompileError> {
    let Some((receiver, method)) = callable_array_parts(callback) else {
        return Ok(None);
    };
    if php_symbol_key(method) != "cases" {
        return Ok(None);
    }
    if static_callable_receiver(checker, receiver, callback.span)?.is_some() {
        return Ok(None);
    }
    let receiver_ty = checker.infer_type(receiver, env)?;
    if checker.invokable_class_for_type(&receiver_ty).is_some() {
        return Ok(None);
    }
    for arg in callback_args {
        checker.infer_type(arg, env)?;
    }
    Ok(Some(PhpType::Array(Box::new(PhpType::Mixed))))
}

/// Provides the Static callable receiver helper used by the callables module.
fn static_callable_receiver(
    checker: &Checker,
    receiver: &Expr,
    span: crate::span::Span,
) -> Result<Option<StaticReceiver>, CompileError> {
    let class_name = match &receiver.kind {
        ExprKind::StringLiteral(class_name) => resolve_class_name(checker, class_name)
            .map(str::to_string),
        ExprKind::ClassConstant { receiver } => {
            Some(resolve_static_receiver_class(checker, receiver, span)?)
        }
        _ => None,
    };
    Ok(class_name.map(|class_name| StaticReceiver::Named(Name::from(class_name))))
}

/// Resolves static receiver class using the available compile-time metadata.
fn resolve_static_receiver_class(
    checker: &Checker,
    receiver: &StaticReceiver,
    span: crate::span::Span,
) -> Result<String, CompileError> {
    // A receiver written `Box<int>::of()` names `Box` until instantiation renames
    // it, and this pass can run on a generic function's template body — which is
    // walked and then stripped, never instantiated.
    let receiver = &receiver.written_class_receiver();
    match receiver {
        // A generic receiver is instantiated into an ordinary named one before type checking;
        // a template has no class to reach through.
        StaticReceiver::Generic(_) => unreachable!(
            "StaticReceiver::Generic must be instantiated by generics::classes"
        ),
        StaticReceiver::Named(name) => resolve_class_name(checker, name.as_str())
            .map(str::to_string)
            .ok_or_else(|| CompileError::new(span, &format!("Undefined class: {}", name))),
        StaticReceiver::Dynamic(_) => Err(CompileError::new(
            span,
            "Dynamic class access is not supported for a class constant",
        )),
        StaticReceiver::Self_ | StaticReceiver::Static => checker
            .current_class
            .clone()
            .ok_or_else(|| CompileError::new(span, "Cannot use self::class outside a class context")),
        StaticReceiver::Parent => {
            let current_class = checker.current_class.as_ref().ok_or_else(|| {
                CompileError::new(span, "Cannot use parent::class outside a class context")
            })?;
            checker
                .classes
                .get(current_class)
                .and_then(|class_info| class_info.parent.clone())
                .ok_or_else(|| {
                    CompileError::new(
                        span,
                        &format!("Class '{}' has no parent class", current_class),
                    )
                })
        }
    }
}

/// Resolves class name using the available compile-time metadata.
fn resolve_class_name<'a>(checker: &'a Checker, class_name: &str) -> Option<&'a str> {
    let wanted = class_name.trim_start_matches('\\');
    checker
        .classes
        .keys()
        .find(|existing| existing.eq_ignore_ascii_case(wanted))
        .map(String::as_str)
}

#[derive(Clone, Copy, PartialEq, Eq)]
/// Ownership class for a callable descriptor selected by a callback expression.
enum CallbackDescriptorEnvOwnership {
    NonHeap,
    Owned,
    Borrowed,
    MaybeOwned,
}

impl CallbackDescriptorEnvOwnership {
    /// Merges ownership from two expression branches using the same conservative lattice as codegen.
    fn merge(self, other: Self) -> Self {
        use CallbackDescriptorEnvOwnership::*;
        match (self, other) {
            (NonHeap, NonHeap) => NonHeap,
            (Owned, Owned) => Owned,
            (Borrowed, Borrowed) => Borrowed,
            (MaybeOwned, _) | (_, MaybeOwned) => MaybeOwned,
            (Owned, Borrowed) | (Borrowed, Owned) => MaybeOwned,
            (NonHeap, x) | (x, NonHeap) => x,
        }
    }
}

/// Returns true when a callback builtin can use a descriptor-backed callback wrapper.
fn callback_builtin_allows_complex_descriptor_env(
    label: &str,
    callback: &Expr,
) -> bool {
    (is_keyed_array_predicate_callback(label) || matches!(
        label,
        "array_map() callback"
            | "array_filter() callback"
            | "array_reduce() callback"
            | "array_walk() callback"
            | "preg_replace_callback() callback"
            | "usort() callback"
            | "uksort() callback"
            | "uasort() callback"
            | "iterator_apply() callback"
            | "array_udiff() comparator"
            | "array_uintersect() comparator"
    ))
        && callback_supports_complex_descriptor_env(callback)
}

/// Returns true when a complex callback expression can be retained in a descriptor environment.
pub(crate) fn callback_supports_complex_descriptor_env(callback: &Expr) -> bool {
    matches!(
        callback_descriptor_env_ownership(callback),
        CallbackDescriptorEnvOwnership::Owned | CallbackDescriptorEnvOwnership::Borrowed
    )
}

/// Classifies descriptor ownership for callback expressions accepted by descriptor wrappers.
fn callback_descriptor_env_ownership(callback: &Expr) -> CallbackDescriptorEnvOwnership {
    match &callback.kind {
        ExprKind::Variable(_) => CallbackDescriptorEnvOwnership::Borrowed,
        ExprKind::Assignment { .. } => CallbackDescriptorEnvOwnership::Borrowed,
        ExprKind::Closure { .. }
        | ExprKind::FirstClassCallable(_)
        | ExprKind::FunctionCall { .. }
        | ExprKind::ClosureCall { .. }
        | ExprKind::ExprCall { .. }
        | ExprKind::MethodCall { .. }
        | ExprKind::NullsafeMethodCall { .. }
        | ExprKind::NullsafeDynamicMethodCall { .. }
        | ExprKind::StaticMethodCall { .. } => CallbackDescriptorEnvOwnership::Owned,
        ExprKind::Ternary {
            then_expr,
            else_expr,
            ..
        } => callback_descriptor_env_ownership(then_expr)
            .merge(callback_descriptor_env_ownership(else_expr)),
        ExprKind::ShortTernary { value, default }
        | ExprKind::NullCoalesce { value, default } => {
            callback_descriptor_env_ownership(value)
                .merge(callback_descriptor_env_ownership(default))
        }
        _ => CallbackDescriptorEnvOwnership::NonHeap,
    }
}

/// Type-checks a callback expression passed to an array-callback builtin (e.g., `array_map()`).
///
/// Resolves the callback to its signature, checks arity, validates parameter types,
/// and returns the inferred return type. Handles `FirstClassCallable`, `Variable`,
/// `StringLiteral`, and `resolve_expr_callable_sig` callback forms.
///
/// Returns the known result type, or Mixed for supported runtime callback dispatch.
/// Unsupported callback forms still require a statically known signature.
pub(crate) fn check_callback_builtin_call(
    checker: &mut Checker,
    callback: &Expr,
    callback_args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
    label: &str,
) -> Result<PhpType, CompileError> {
    checker.with_internal_callback_binding(|checker| {
        check_callback_builtin_call_in_engine_frame(
            checker,
            callback,
            callback_args,
            span,
            env,
            label,
        )
    })
}

/// Type-checks a callback builtin's callback after the caller's `strict_types` setting has been
/// suspended, matching the coercive frame PHP's engine invokes such callbacks from.
fn check_callback_builtin_call_in_engine_frame(
    checker: &mut Checker,
    callback: &Expr,
    callback_args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
    label: &str,
) -> Result<PhpType, CompileError> {
    if checker.expr_call_complex_callee_needs_runtime_capture(callback)
        && !callback_builtin_allows_complex_descriptor_env(label, callback)
    {
        return Err(CompileError::new(
            callback.span,
            &format!(
                "{} does not support complex expressions that select captured callables at runtime",
                label
            ),
        ));
    }

    if let ExprKind::FirstClassCallable(target) = &callback.kind {
        let declared = checker.resolve_first_class_callable_sig(target, span, env)?;
        let callback_args = walk_surplus_trimmed(label, callback_args, &declared);
        let sig = checker.specialize_first_class_callable_target(target, callback_args, span, env)?;
        return checker.check_engine_invoked_callback_call(&sig, callback_args, span, env, label);
    }

    if let ExprKind::Variable(var_name) = &callback.kind {
        if let Some(target) = checker.first_class_callable_targets.get(var_name).cloned() {
            let declared = checker.resolve_first_class_callable_sig(&target, span, env)?;
            let callback_args = walk_surplus_trimmed(label, callback_args, &declared);
            let sig =
                checker.specialize_first_class_callable_target(&target, callback_args, span, env)?;
            checker.callable_sigs.insert(var_name.clone(), sig.clone());
            checker
                .closure_return_types
                .insert(var_name.clone(), sig.return_type.clone());
            return checker.check_engine_invoked_callback_call(&sig, callback_args, span, env, label);
        }
    }

    if let ExprKind::StringLiteral(cb_name) = &callback.kind {
        // PHP's `'Class::method'` names the static method `['Class', 'method']` names, and
        // the EIR lowering already binds it (`resolve_static_string_callable`). Checking it
        // as that pair keeps the two spellings on one path instead of reporting the string
        // as an undefined function.
        if let Some((class, method)) = cb_name.rsplit_once("::") {
            if !class.is_empty() && !method.is_empty() {
                let pair = Expr::new(
                    ExprKind::ArrayLiteral(vec![
                        Expr::new(ExprKind::StringLiteral(class.to_string()), callback.span),
                        Expr::new(ExprKind::StringLiteral(method.to_string()), callback.span),
                    ]),
                    callback.span,
                );
                return check_callback_builtin_call_in_engine_frame(
                    checker, &pair, callback_args, span, env, label,
                );
            }
        }
        // A marked failed body is walked again before the descriptor promotion below
        // re-resolves the signature, so the promotion starts from the settled one.
        checker.rewalk_marked_callable_target(cb_name, callback_args, span, env)?;
        // A literal callee name is a DESCRIPTOR target: the invoker's tail collector may hand
        // this function a named entry, so its collector has to be compiled for the descriptor
        // container before its signature is read here.
        checker.promote_descriptor_variadic_container(cb_name.as_str())?;
        if let Some(sig) = checker.functions.get(cb_name.as_str()).cloned() {
            let callback_args = walk_surplus_trimmed(label, callback_args, &sig);
            return checker.check_engine_invoked_callback_call(&sig, callback_args, span, env, label);
        }
        if let Some(decl) = checker.fn_decls.get(cb_name.as_str()).cloned() {
            let callback_args = if is_array_walk_label(label) && decl.variadic.is_none() && callback_args.len() > decl.params.len() {
                &callback_args[..decl.params.len()]
            } else {
                callback_args
            };
            let effective_arg_count = callback_args.len();
            let required = decl.defaults.iter().filter(|default| default.is_none()).count();
            if decl.variadic.is_some() {
                if effective_arg_count < required {
                    return Err(CompileError::new(
                        span,
                        &format!(
                            "Function '{}' expects at least {} arguments, got {}",
                            cb_name, required, effective_arg_count
                        ),
                    ));
                }
            } else if effective_arg_count < required || effective_arg_count > decl.params.len() {
                return Err(CompileError::new(
                    span,
                    &format!(
                        "Function '{}' expects {} arguments, got {}",
                        cb_name,
                        Checker::format_fixed_or_range_arity(required, decl.params.len()),
                        effective_arg_count
                    ),
                ));
            }
            // Keep function-variant discovery, but do not treat scalar dummy args
            // as authoritative parameter types for callbacks over refcounted arrays. The
            // errors of a failed body are still reported (`failed_callback_body_errors`),
            // unless an opaque placeholder argument may have caused them.
            if let Err(error) = checker.check_function_call(cb_name, callback_args, span, env) {
                if !callback_args_have_opaque_placeholder(callback_args, env) {
                    if let Some(body_errors) = checker.failed_callback_body_errors(&error)
                    {
                        return Err(body_errors);
                    }
                }
            }
            return Ok(PhpType::Int);
        }
        // A BUILTIN named by string. `check_function_call` below resolves user functions and
        // variant groups only — builtins are resolved one level up, where a call expression is
        // inferred — so `array_map('strlen', $a)` reported "Undefined function: strlen" inside
        // any function body (and, on `origin/main`, at the top level too).
        if let Some(builtin_name) = canonical_builtin_function_name(cb_name) {
            // An opaque element (a `mixed` or not-yet-known array) is a `never` placeholder so a
            // USER callback's declaration is not compared against it. A builtin has no
            // declaration to defer: it takes the value gradually and checks it at run time, as
            // php does. `array_map('current', $rows)` over Doctrine's scalar rows and
            // `array_map('spl_object_id', $this->snapshot)` were refused ("current() argument
            // must be array"), and `Paginator` / `PersistentCollection` went to the interpreter.
            // Only a builtin the runtime string dispatch can wrap for a gradual element is widened:
            // one it cannot (`current()`, whose cursor lowering is static-only) stays refused and
            // its class keeps running in the interpreter, which calls it correctly.
            let mut builtin_env = env.clone();
            // The checker runs before the module's runtime features are known; a builtin the
            // features would exclude is linked by its own requirement once it is called.
            let gradual_wrapper = crate::codegen_support::callable_dispatch::runtime_builtin_wrapper_supported(
                &builtin_name,
                Some(&PhpType::Mixed),
                crate::codegen_support::RuntimeFeatures::all(),
            );
            let mut widened = false;
            for arg in callback_args.iter().filter(|_| gradual_wrapper) {
                if let ExprKind::Variable(name) = &arg.kind {
                    if name.starts_with(CALLBACK_ARG_PLACEHOLDER_PREFIX)
                        && builtin_env.get(name) == Some(&PhpType::Never)
                    {
                        builtin_env.insert(name.clone(), PhpType::Mixed);
                        widened = true;
                    }
                }
            }
            // The signature is the one a first-class callable of the same builtin gets, with the
            // same refusals and the same library requirements, so `'strlen'` and `strlen(...)`
            // cannot drift apart. A gradual element takes the builtin's own check instead, which
            // accepts the widened placeholder.
            if !widened {
                let key = crate::names::php_symbol_key(cb_name.trim_start_matches('\\'));
                if let Some(message) = crate::builtins::registry::first_class_callable_rejection(&key) {
                    return Err(CompileError::new(span, message));
                }
                if let Some(sig) = crate::types::first_class_callable_builtin_sig(&key) {
                    // A builtin whose enforced minimum is BELOW the number of parameters the
                    // signature leaves undefaulted takes its own check instead: `array_keys`
                    // declares `$filter_value` without a default (the search form needs it) yet
                    // `array_keys($a)` is valid, so `array_map('array_keys', $rows)` was refused
                    // with "expects 2 to 3 arguments, got 1" by the signature's arity.
                    let undefaulted = sig
                        .defaults
                        .iter()
                        .take(sig.params.len())
                        .filter(|default| default.is_none())
                        .count();
                    let enforced_min = crate::builtins::registry::enforced_arity_bounds(&key)
                        .map(|(min, _)| min);
                    if enforced_min.is_none_or(|min| min >= undefaulted) {
                        checker.require_first_class_callable_builtin_libraries(&key);
                        return checker.check_known_callable_call(&sig, callback_args, span, env, label);
                    }
                }
            }
            if let Some(ret_ty) =
                checker.check_builtin(&builtin_name, callback_args, span, &builtin_env)?
            {
                return Ok(ret_ty);
            }
            return Ok(PhpType::Int);
        }
        return checker.check_function_call(cb_name, callback_args, span, env);
    }

    // A declared `callable` local copied out of an array or another value reaches the builtin
    // as a boxed value with no static descriptor, so its result is boxed like any runtime
    // callback. A `callable` parameter keeps the signature its callers bound to it.
    let boxed_declared_callable = matches!(&callback.kind, ExprKind::Variable(name)
        if env.get(name) == Some(&PhpType::DeclaredCallable)
            && !checker.callable_param_names.contains(name));
    if !boxed_declared_callable {
        if let Some(sig) = checker.resolve_expr_callable_sig(callback, env)? {
            if matches!(callback.kind, ExprKind::Closure { .. }) {
                return checker.check_engine_invoked_userland_callback_call(
                    &sig,
                    callback_args,
                    span,
                    env,
                    label,
                );
            }
            let callback_args = walk_surplus_trimmed(label, callback_args, &sig);
            return checker.check_engine_invoked_callback_call(&sig, callback_args, span, env, label);
        }
    }

    if let Some(ret_ty) =
        check_object_or_array_callable_call(
            checker,
            callback,
            callback_args,
            span,
            env,
            false,
            callback_builtin_allows_runtime_callable_array(label),
            false,
        )?
    {
        return Ok(ret_ty);
    }

    let callback_ty = checker.infer_type(callback, env)?;
    if (matches!(label, "array_map() callback" | "array_filter() callback")
        || is_keyed_array_predicate_callback(label)
        || is_set_comparator_callback(label))
        && matches!(callback_ty.codegen_repr(), PhpType::Mixed | PhpType::Callable | PhpType::Void)
    {
        // Boxed array reads erase callable signatures. The map runtime resolves
        // these values and validates the selected target's argument contract. The set
        // comparators normalize the value into a descriptor the same way, which is also
        // what a `callable` parameter no caller has bound yet needs.
        checker.record_unresolved_callee_argument_aliases(callback_args);
        for arg in callback_args {
            checker.infer_type(arg, env)?;
        }
        return Ok(PhpType::Mixed);
    }
    if callback_builtin_allows_runtime_string_descriptor(label) && callback_ty == PhpType::Str {
        for arg in callback_args {
            checker.infer_type(arg, env)?;
        }
        return Ok(PhpType::Mixed);
    }
    if (callback_builtin_allows_runtime_string_descriptor(label)
        && type_may_hold_runtime_callable(&callback_ty))
        || (matches!(label, "usort() callback" | "uksort() callback" | "uasort() callback")
            && (callback_ty.codegen_repr() == PhpType::Callable || callback_ty.is_callable_like()))
    {
        // Sort emitters already invoke descriptors and validate their selected
        // targets at runtime. A callable-returning factory may have no static
        // signature, including when evaluating it always throws.
        for arg in callback_args {
            checker.infer_type(arg, env)?;
        }
        return Ok(PhpType::Mixed);
    }

    Err(CompileError::new(
        callback.span,
        &format!("{} must have a statically known callable signature", label),
    ))
}

/// Returns whether a gradual value may select a callable descriptor at runtime.
fn type_may_hold_runtime_callable(ty: &PhpType) -> bool {
    match ty {
        PhpType::Callable | PhpType::DeclaredCallable | PhpType::Mixed => true,
        PhpType::Object(class_name) => class_name
            .trim_start_matches('\\')
            .eq_ignore_ascii_case("Closure"),
        PhpType::Union(members) => members.iter().any(type_may_hold_runtime_callable),
        _ => false,
    }
}

/// Returns true when a callback builtin can resolve string callbacks at runtime.
fn callback_builtin_allows_runtime_string_descriptor(label: &str) -> bool {
    is_keyed_array_predicate_callback(label) || is_set_comparator_callback(label) || matches!(
        label,
        "array_map() callback"
            | "array_filter() callback"
            | "array_reduce() callback"
            | "array_walk() callback"
            // Both walks go to `crate::array_walk_prelude`, which calls the callback the way
            // php does, so a callable known only at run time needs no static binding.
            | "array_walk_recursive() callback"
            | "preg_replace_callback() callback"
            | "usort() callback"
            | "uksort() callback"
            | "uasort() callback"
            // The set comparators acquire their descriptor at run time
            // (`boxed_set_comparator::lower_comparator`), so a callable known only then -- a
            // `callable` parameter, a `mixed` value -- needs no static signature.
            | "array_udiff() comparator"
            | "array_uintersect() comparator"
    )
}

/// Returns true when a callback builtin has codegen support for runtime-selected callable arrays.
fn callback_builtin_allows_runtime_callable_array(label: &str) -> bool {
    is_keyed_array_predicate_callback(label) || is_set_comparator_callback(label) || matches!(
        label,
        "array_map() callback"
            | "array_filter() callback"
            | "array_reduce() callback"
            | "array_walk() callback"
            // Both walks go to `crate::array_walk_prelude`, which calls the callback the way
            // php does, so a callable known only at run time needs no static binding.
            | "array_walk_recursive() callback"
            | "preg_replace_callback() callback"
            | "usort() callback"
            | "uksort() callback"
            | "uasort() callback"
            | "iterator_apply() callback"
    )
}

/// Identifies the comparators of `array_udiff()`, `array_uintersect()` and their key-aware
/// relatives: `crate::builtins::array::set_comparator::check` labels them `<name>() comparator`
/// and `<name>() key comparator`. Their lowering normalizes any callable value into a
/// descriptor at run time, so a comparator needs no static signature.
fn is_set_comparator_callback(label: &str) -> bool {
    label.ends_with("() comparator") || label.ends_with("() key comparator")
}

/// Identifies callback sites backed by the keyed, boxed predicate invoker.
fn is_keyed_array_predicate_callback(label: &str) -> bool {
    matches!(label, "array_find() callback" | "array_any() callback" | "array_all() callback")
}

/// Converts a static `call_user_func_array()` argument container into ordinary call arguments.
///
/// String keys become named arguments while integer keys remain positional, matching the EIR
/// helper that lowers the same literal container into descriptor arguments.
fn static_call_user_func_array_args(arg_array: &Expr) -> Option<Vec<Expr>> {
    match &arg_array.kind {
        ExprKind::ArrayLiteral(items) => Some(items.clone()),
        ExprKind::ArrayLiteralAssoc(pairs) => {
            let mut args = Vec::with_capacity(pairs.len());
            for (key, value) in pairs {
                match &key.kind {
                    ExprKind::StringLiteral(name) => args.push(Expr::new(
                        ExprKind::NamedArg {
                            name: name.clone(),
                            value: Box::new(value.clone()),
                        },
                        value.span,
                    )),
                    ExprKind::IntLiteral(_) => args.push(value.clone()),
                    _ => return None,
                }
            }
            Some(args)
        }
        _ => None,
    }
}

/// Rejects static CUFA values that the descriptor invoker cannot publish back into an array
/// element. Direct builtin calls have a dedicated element write-back path, while CUFA only
/// accepts independently addressable reference storage.
fn validate_static_cufa_reference_arguments(
    sig: &FunctionSig,
    args: &[Expr],
    callee_desc: &str,
) -> Result<(), CompileError> {
    let regular_param_count = call_args::regular_param_count(sig);
    let variadic_index = crate::types::signatures::variadic_param_index(sig);
    let mut positional_index = 0usize;

    for arg in args {
        let (param_index, storage_arg) = match &arg.kind {
            ExprKind::NamedArg { name, value } => (
                call_args::named_param_index(sig, regular_param_count, name)
                    .or(variadic_index),
                value.as_ref(),
            ),
            _ => {
                let index = if positional_index < regular_param_count {
                    Some(positional_index)
                } else {
                    variadic_index
                };
                positional_index += 1;
                (index, arg)
            }
        };
        let Some(param_index) = param_index else {
            continue;
        };
        if !sig.ref_params.get(param_index).copied().unwrap_or(false)
            || !matches!(storage_arg.kind, ExprKind::ArrayAccess { .. })
        {
            continue;
        }
        let param_name = sig
            .params
            .get(param_index)
            .map(|(name, _)| name.as_str())
            .unwrap_or("arg");
        return Err(CompileError::new(
            storage_arg.span,
            &format!(
                "{} parameter ${} cannot bind an array element by reference through callable descriptor dispatch; call the target directly or bind the element to a reference variable first",
                callee_desc, param_name
            ),
        ));
    }
    Ok(())
}


/// Returns the type the final-pass re-walk of a marked failed body binds each untyped
/// parameter to for a variable `call_user_func_array` argument list (or a sole spread source),
/// or `None` when the source is no array storage (an iterator or an object the call refuses or
/// iterates at run time).
///
/// The rules follow the spread binder (`spread_source_element_type`): a packed or keyed list
/// binds its value type, and a declared `array` or a `mixed` value binds `mixed`. A union of
/// array shapes binds the union of its members' value types (`mixed` when one of them is
/// `mixed`), so `array<int>|array<float>` binds `int|float` as a packed `array<int|float>`
/// does. An empty list (`never`) binds `mixed` as well, so a body error that no argument
/// decides is still reported. Only a body whose first walk already ran is re-walked here: a
/// string `call_user_func_array` callee without a by-reference parameter first walks through
/// a spread of the list, which refuses a union of array shapes as on main.
fn variable_list_value_type(list_ty: &PhpType) -> Option<PhpType> {
    let value_ty = array_storage_value_type(list_ty)?;
    Some(if value_ty == PhpType::Never { PhpType::Mixed } else { value_ty })
}

/// Returns the value type of an array-storage source for `variable_list_value_type`, keeping
/// `never` for an empty list so a union with one joins the other members' value type.
fn array_storage_value_type(list_ty: &PhpType) -> Option<PhpType> {
    match list_ty {
        PhpType::Array(elem_ty) => Some((**elem_ty).clone()),
        PhpType::AssocArray { value, .. } => Some((**value).clone()),
        PhpType::Mixed => Some(PhpType::Mixed),
        ty if ty.is_php_array() => Some(PhpType::Mixed),
        PhpType::Union(members) => {
            let mut value_tys = Vec::new();
            for member in members {
                let value_ty = array_storage_value_type(member)?;
                if value_ty != PhpType::Never {
                    value_tys.push(value_ty);
                }
            }
            Some(if value_tys.is_empty() {
                PhpType::Never
            } else {
                normalize_union_members(value_tys)
            })
        }
        _ => None,
    }
}

/// Walks a marked failed body of the function `name` again for a `call_user_func_array` call
/// over the variable argument list `arg_array`, binding its untyped by-value parameters and
/// variadic tail to the list's value type (`rewalk_marked_function_from_initial_params`).
///
/// It runs before the call reads the callee's signature, whether the callee is named by a
/// string or by a first-class callable, so a body error the final pass would otherwise drop
/// as stale is reported for this statement.
fn rewalk_marked_function_over_variable_list(
    checker: &mut Checker,
    name: &str,
    arg_array: &Expr,
    env: &TypeEnv,
) -> Result<(), CompileError> {
    let name = checker
        .canonical_function_name_folded(name)
        .unwrap_or_else(|| name.to_string());
    let list_ty = checker.infer_type(arg_array, env)?;
    match variable_list_value_type(&list_ty) {
        Some(value_ty) => checker.rewalk_marked_function_from_initial_params(&name, &value_ty),
        None => Ok(()),
    }
}

/// Walks a marked failed body of the function `name` again for a `call_user_func` call with
/// the arguments `call_args`, before the call reads the callee's signature.
///
/// Positional arguments and spreads of array storage the spread binder accepts (an array, a
/// keyed array, a declared `array`, `mixed`) re-walk through `check_function_call`, like a
/// direct call. The binder refuses a union of array shapes (`array<int>|array<string, int>`),
/// so a call whose only argument spreads one binds its parameters directly to the union's value
/// type (`rewalk_marked_function_from_initial_params`). Any other spread, an `iterable` or an
/// object that only a runtime iterator walk unpacks, keeps the provisional signature, as does a
/// union spread beside other arguments.
fn rewalk_marked_descriptor_call_target(
    checker: &mut Checker,
    name: &str,
    call_args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<(), CompileError> {
    let mut binder_accepts_spreads = true;
    let mut sole_spread_value_ty = None;
    for arg in call_args {
        let ExprKind::Spread(inner) = &arg.kind else {
            continue;
        };
        let ty = checker.infer_type(inner, env)?;
        if spread_binder_accepts_source(&ty) {
            continue;
        }
        binder_accepts_spreads = false;
        if call_args.len() == 1 {
            sole_spread_value_ty = variable_list_value_type(&ty);
        }
    }
    if binder_accepts_spreads {
        return checker.rewalk_marked_callable_target(name, call_args, span, env);
    }
    let Some(value_ty) = sole_spread_value_ty else {
        return Ok(());
    };
    let name = checker
        .canonical_function_name_folded(name)
        .unwrap_or_else(|| name.to_string());
    checker.rewalk_marked_function_from_initial_params(&name, &value_ty)
}

/// Reports whether the spread binder (`spread_source_element_type`) unpacks a source of type
/// `ty` statically: an array, a keyed array, a declared `array` or a `mixed` value. It refuses
/// a union of array shapes, which only the descriptor paths accept.
fn spread_binder_accepts_source(ty: &PhpType) -> bool {
    matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed)
        || ty.is_php_array()
}

/// Type-checks a `call_user_func_array` call: resolves the callback (first-class callable,
/// variable-bound callable, string name, extern/builtin, or object/array descriptor),
/// validates the argument array, and returns the callee's inferred return type (or `Mixed`
/// for runtime-opaque callables). Arity (exactly 2) is pre-validated by the registry.
pub(crate) fn check_call_user_func_array(
    checker: &mut Checker,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    for arg in args {
        checker.infer_type(arg, env)?;
    }
    check_call_user_func_array_callback(checker, "call_user_func_array", args, span, env)
}

/// Type-checks a `forward_static_call_array` call as `check_call_user_func_array` does, with the
/// callback bound coercively.
///
/// The callback and the argument array are evaluated in the calling file's `strict_types` mode,
/// then php-src binds the callback from its internal frame, which is never strict.
pub(crate) fn check_forward_static_call_array(
    checker: &mut Checker,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    for arg in args {
        checker.infer_type(arg, env)?;
    }
    checker.with_weak_param_binding(|checker| {
        check_call_user_func_array_callback(checker, "forward_static_call_array", args, span, env)
    })
}

/// Checks the callback of a `call_user_func_array`-shaped call against its argument array,
/// once both are inferred, in the checker's current `strict_types` mode; `name` is the builtin
/// called, which the diagnostics name.
fn check_call_user_func_array_callback(
    checker: &mut Checker,
    name: &str,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    let callback_desc = format!("{name}() callback");
    let static_args = static_call_user_func_array_args(&args[1]);
    if let ExprKind::FirstClassCallable(target) = &args[0].kind {
        let sig = if let Some(elems) = static_args.as_deref() {
            checker.specialize_first_class_callable_target(target, elems, span, env)?
        } else {
            if let CallableTarget::Function(name) = target {
                rewalk_marked_function_over_variable_list(checker, name.as_str(), &args[1], env)?;
            }
            checker.resolve_first_class_callable_sig(target, span, env)?
        };
        validate_call_user_func_array_dynamic_arg_array(checker, name, &sig, &args[1], span, env)?;
        if let Some(elems) = static_args.as_deref() {
            validate_static_cufa_reference_arguments(
                &sig,
                elems,
                &callback_desc,
            )?;
            if let Some(ret_ty) = checker
                .infer_contextual_first_class_builtin_call(target, elems, span, env)?
            {
                return Ok(ret_ty);
            }
        }
        let arg_array_ty = checker.infer_type(&args[1], env)?;
        specialize_dynamic_assoc_variadic_first_class_callback(
            checker,
            target,
            &sig,
            &arg_array_ty,
        )?;
        if let Some(elems) = static_args.as_deref() {
            let strict_sig = checker.first_class_prelude_strict_adapter_signature(target, &sig);
            let desc = adapter_callback_desc(
                checker,
                &strict_sig,
                first_class_function_name(target),
                "call_user_func_array() callback",
            );
            let ret_ty = checker.check_known_callable_call_by_value(
                strict_sig.as_ref().unwrap_or(&sig),
                elems,
                span,
                env,
                &desc,
            )?;
            return Ok(ret_ty);
        }
        return Ok(sig.return_type);
    }
    if let ExprKind::Variable(var_name) = &args[0].kind {
        if let Some(target) = checker.first_class_callable_targets.get(var_name).cloned() {
            let sig = if let Some(elems) = static_args.as_deref() {
                checker.specialize_first_class_callable_target(&target, elems, span, env)?
            } else {
                if let CallableTarget::Function(name) = &target {
                    rewalk_marked_function_over_variable_list(
                        checker,
                        name.as_str(),
                        &args[1],
                        env,
                    )?;
                }
                checker.resolve_first_class_callable_sig(&target, span, env)?
            };
            checker.callable_sigs.insert(var_name.clone(), sig.clone());
            checker
                .closure_return_types
                .insert(var_name.clone(), sig.return_type.clone());
            validate_call_user_func_array_dynamic_arg_array(
                checker,
                name,
                &sig,
                &args[1],
                span,
                env,
            )?;
            if let Some(elems) = static_args.as_deref() {
                validate_static_cufa_reference_arguments(
                    &sig,
                    elems,
                    &callback_desc,
                )?;
                if let Some(ret_ty) = checker
                    .infer_contextual_first_class_builtin_call(&target, elems, span, env)?
                {
                    return Ok(ret_ty);
                }
            }
            let arg_array_ty = checker.infer_type(&args[1], env)?;
            specialize_dynamic_assoc_variadic_first_class_callback(
                checker,
                &target,
                &sig,
                &arg_array_ty,
            )?;
            if let Some(elems) = static_args.as_deref() {
                let strict_sig =
                    checker.first_class_prelude_strict_adapter_signature(&target, &sig);
                let desc = adapter_callback_desc(
                    checker,
                    &strict_sig,
                    first_class_function_name(&target),
                    "call_user_func_array() callback",
                );
                let ret_ty = checker.check_known_callable_call_by_value(
                    strict_sig.as_ref().unwrap_or(&sig),
                    elems,
                    span,
                    env,
                    &desc,
                )?;
                return Ok(ret_ty);
            }
            return Ok(sig.return_type);
        }
    }
    if let ExprKind::StringLiteral(cb_name) = &args[0].kind {
        if let Some(extern_name) = checker.canonical_extern_function_name_folded(cb_name) {
            if let Some(elems) = static_args.as_deref() {
                let ret_ty =
                    checker.check_extern_function_call(&extern_name, elems, span, env)?;
                return Ok(ret_ty);
            }
            if let Some(sig) = checker.functions.get(extern_name.as_str()).cloned() {
                return Ok(sig.return_type);
            }
        }
        if let Some(builtin_name) = canonical_builtin_function_name(cb_name) {
            if let Some(elems) = static_args.as_deref() {
                if let Some(sig) = crate::types::first_class_callable_builtin_sig(&builtin_name) {
                    validate_static_cufa_reference_arguments(
                        &sig,
                        elems,
                        &callback_desc,
                    )?;
                }
                if let Some(ret_ty) = checker.check_builtin(&builtin_name, elems, span, env)? {
                    checker
                        .first_class_builtin_call_types
                        .insert(span, ret_ty.clone());
                    return Ok(ret_ty);
                }
            }
            if let Some(sig) = crate::types::first_class_callable_builtin_sig(&builtin_name)
            {
                return Ok(sig.return_type);
            }
        }
        let cb_name = checker
            .canonical_function_name_folded(cb_name)
            .unwrap_or_else(|| cb_name.clone());
        if !checker.functions.contains_key(cb_name.as_str()) {
            if let Some(decl) = checker.fn_decls.get(cb_name.as_str()).cloned() {
                if decl.ref_params.iter().any(|is_ref| *is_ref)
                    && static_args.is_none()
                {
                    let param_types =
                        checker.initial_function_param_types(&cb_name, &decl)?;
                    checker.resolve_function_signature(&cb_name, &decl, param_types)?;
                }
            }
        }
        // A marked failed body is walked again before the descriptor promotion below
        // re-resolves the signature, so the promotion starts from the settled one.
        if let Some(elems) = static_args.as_deref() {
            checker.rewalk_marked_callable_target(&cb_name, elems, span, env)?;
        } else {
            rewalk_marked_function_over_variable_list(checker, &cb_name, &args[1], env)?;
        }
        // A literal callee name is a DESCRIPTOR target: the invoker's tail collector may hand
        // this function a named entry, so its collector has to be compiled for the descriptor
        // container before its signature is read here.
        checker.promote_descriptor_variadic_container(cb_name.as_str())?;
        if let Some(sig) = checker.functions.get(cb_name.as_str()).cloned() {
            validate_call_user_func_array_dynamic_arg_array(
                checker,
                name,
                &sig,
                &args[1],
                span,
                env,
            )?;
            let arg_array_ty = checker.infer_type(&args[1], env)?;
            if matches!(arg_array_ty, PhpType::AssocArray { .. }) && sig.variadic.is_some()
            {
                specialize_dynamic_assoc_variadic_user_callback(
                    checker,
                    &cb_name,
                    &sig,
                )?;
            }
            if let Some(elems) = static_args.as_deref() {
                let strict_sig =
                    checker.prelude_strict_adapter_signature(Some(&cb_name), None, None, &sig);
                let desc = adapter_callback_desc(
                    checker,
                    &strict_sig,
                    Some(cb_name.as_str()),
                    "call_user_func_array() callback",
                );
                let ret_ty = checker.check_known_callable_call_by_value(
                    strict_sig.as_ref().unwrap_or(&sig),
                    elems,
                    span,
                    env,
                    &desc,
                )?;
                return Ok(ret_ty);
            }
            return Ok(sig.return_type.clone());
        }
        if let Some(elems) = static_args.as_deref() {
            let ret_ty = checker.check_function_call(&cb_name, elems, span, env)?;
            return Ok(ret_ty);
        }
        if checker.fn_decls.contains_key(cb_name.as_str()) {
            let spread_args = vec![Expr::new(
                ExprKind::Spread(Box::new(args[1].clone())),
                args[1].span,
            )];
            let ret_ty = checker.check_function_call(&cb_name, &spread_args, span, env)?;
            return Ok(ret_ty);
        }
        let arg_array_ty = checker.infer_type(&args[1], env)?;
        if checker.eval_barrier_active && !cb_name.contains("::") {
            if !call_user_func_array_arg_container_is_supported(&arg_array_ty) {
                return Err(CompileError::new(
                    args[1].span,
                    &format!("{name}() second argument must be an array"),
                ));
            }
            return Ok(PhpType::Mixed);
        }
        // A string-literal callback that matched no extern, builtin, user function,
        // or fn_decl is an undefined function. Reject plain function-name callbacks
        // here instead of falling through to the generic `Str` acceptance below
        // (which returns Mixed and defers the unknown name to a dangling symbol /
        // mangle escape at codegen). Strings containing "::" are static-method
        // forms and keep their existing fall-through path.
        if !cb_name.contains("::") {
            return Err(CompileError::new(
                args[0].span,
                &format!("Undefined function: {}", cb_name),
            ));
        }
    }
    let arg_array_ty = checker.infer_type(&args[1], env)?;
    if call_user_func_array_arg_container_is_runtime_opaque(&arg_array_ty) {
        if let Some(ret_ty) =
            infer_object_or_array_callable_runtime_return(checker, &args[0], env)?
        {
            return Ok(ret_ty);
        }
    }
    let spread_args = vec![Expr::new(
        ExprKind::Spread(Box::new(args[1].clone())),
        args[1].span,
    )];
    if let Some(ret_ty) =
        check_object_or_array_callable_call(
            checker,
            &args[0],
            &spread_args,
            span,
            env,
            true,
            true,
            false,
        )?
    {
        if !call_user_func_array_arg_container_is_supported(&arg_array_ty) {
            return Err(CompileError::new(
                args[1].span,
                &format!("{name}() second argument must be an array"),
            ));
        }
        return Ok(ret_ty);
    }
    if let Some(sig) = checker.resolve_expr_callable_sig(&args[0], env)? {
        validate_call_user_func_array_dynamic_arg_array(checker, name, &sig, &args[1], span, env)?;
        if let Some(elems) = static_args.as_deref() {
            let ret_ty = checker.check_known_callable_call_by_value(
                &sig,
                elems,
                span,
                env,
                &callback_desc,
            )?;
            return Ok(ret_ty);
        }
        return Ok(sig.return_type.clone());
    }
    let callback_ty = checker.infer_type(&args[0], env)?;
    if callback_ty == PhpType::Str
        && call_user_func_array_arg_container_is_supported(&arg_array_ty)
    {
        // The argument LIST is the second argument, and an unresolved callee may bind an element
        // of it by reference, so the local holding that array loses kill/retype eligibility. An
        // array LITERAL there is not aliasable (PHP refuses to bind a literal element by
        // reference) and `record_reference_alias_root` correctly stops at it.
        checker.record_unresolved_callee_argument_aliases(&args[1..]);
        return Ok(PhpType::Mixed);
    }
    if matches!(callback_ty, PhpType::Callable | PhpType::DeclaredCallable | PhpType::Mixed | PhpType::Union(_))
        && call_user_func_array_arg_container_is_supported(&arg_array_ty)
    {
        // A Mixed/Union callback is validated and dispatched at runtime by tag
        // (string name, closure, or array), matching PHP's runtime callable check.
        checker.record_unresolved_callee_argument_aliases(&args[1..]);
        return Ok(PhpType::Mixed);
    }
    Err(CompileError::new(
        args[0].span,
        &format!("{name}() callback must be callable"),
    ))
}

/// Type-checks a `call_user_func` call: resolves the callback the same way as
/// `check_call_user_func_array` and checks it against `args[1..]`, returning the callee's inferred
/// return type (or `Mixed` for runtime-opaque callables). Arity (at least 1) is pre-validated.
pub(crate) fn check_call_user_func(
    checker: &mut Checker,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    infer_call_user_func_args(checker, args, env)?;
    check_call_user_func_callback(checker, "call_user_func", args, span, env)
}

/// Type-checks a `forward_static_call` call as `check_call_user_func` does, with the callback
/// bound coercively.
///
/// The callback and its arguments are evaluated in the calling file's `strict_types` mode, then
/// php-src binds the callback from its internal frame, which is never strict.
pub(crate) fn check_forward_static_call(
    checker: &mut Checker,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    infer_call_user_func_args(checker, args, env)?;
    if checker.current_class.is_none() && names_func_args_construct(args) {
        // php-src accepts this callable, then throws its class-scope `Error` without calling
        // it; the lowering throws that `Error` once the arguments are evaluated.
        return Ok(PhpType::Mixed);
    }
    checker.with_weak_param_binding(|checker| {
        check_call_user_func_callback(checker, "forward_static_call", args, span, env)
    })
}

/// Returns whether a `forward_static_call()` callback, positional or named `callback:`, is the
/// literal name of `func_get_args()`, `func_get_arg()` or `func_num_args()`, which have no
/// callable signature.
fn names_func_args_construct(args: &[Expr]) -> bool {
    let callback = args.iter().find_map(|arg| match &arg.kind {
        ExprKind::NamedArg { name, value } if name == "callback" => Some(value.as_ref()),
        ExprKind::NamedArg { .. } | ExprKind::Spread(_) => None,
        _ => Some(arg),
    });
    let Some(ExprKind::StringLiteral(name)) = callback.map(|callback| &callback.kind) else {
        return false;
    };
    let name = name.strip_prefix('\\').unwrap_or(name);
    ["func_get_args", "func_get_arg", "func_num_args"]
        .iter()
        .any(|construct| name.eq_ignore_ascii_case(construct))
}

/// Infers the callback and the arguments of a `call_user_func`-shaped call.
fn infer_call_user_func_args(
    checker: &mut Checker,
    args: &[Expr],
    env: &TypeEnv,
) -> Result<(), CompileError> {
    for (index, arg) in args.iter().enumerate() {
        if index == 0 {
            checker.infer_type(arg, env)?;
        } else {
            checker.infer_descriptor_call_arg_type_by_value(arg, env)?;
        }
    }
    Ok(())
}

/// Checks the callback of a `call_user_func`-shaped call against `args[1..]`, once they are
/// inferred, in the checker's current `strict_types` mode; `name` is the builtin called, which
/// the diagnostics name.
fn check_call_user_func_callback(
    checker: &mut Checker,
    name: &str,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    let callback_desc = format!("{name}() callback");
    let has_traversable_spread =
        checker.descriptor_call_has_traversable_spread(&args[1..], env)?;
    if let ExprKind::FirstClassCallable(target) = &args[0].kind {
        if let Some(ret_ty) = checker.infer_contextual_first_class_builtin_call(
            target,
            &args[1..],
            span,
            env,
        )? {
            return Ok(ret_ty);
        }
        if let CallableTarget::Function(name) = target {
            rewalk_marked_descriptor_call_target(checker, name.as_str(), &args[1..], span, env)?;
        }
        let sig = if has_traversable_spread {
            checker.resolve_first_class_callable_sig(target, span, env)?
        } else {
            checker.specialize_first_class_callable_target_for_descriptor_call(
                target,
                &args[1..],
                span,
                env,
            )?
        };
        let strict_sig = checker.first_class_prelude_strict_adapter_signature(target, &sig);
        let desc = adapter_callback_desc(
            checker,
            &strict_sig,
            first_class_function_name(target),
            "call_user_func() callback",
        );
        let ret_ty = checker.check_known_callable_call_by_value(
            strict_sig.as_ref().unwrap_or(&sig),
            &args[1..],
            span,
            env,
            &desc,
        )?;
        return Ok(ret_ty);
    }
    if let ExprKind::Variable(var_name) = &args[0].kind {
        if let Some(target) = checker.first_class_callable_targets.get(var_name).cloned() {
            if let Some(ret_ty) = checker.infer_contextual_first_class_builtin_call(
                &target,
                &args[1..],
                span,
                env,
            )? {
                return Ok(ret_ty);
            }
            if let CallableTarget::Function(name) = &target {
                rewalk_marked_descriptor_call_target(
                    checker,
                    name.as_str(),
                    &args[1..],
                    span,
                    env,
                )?;
            }
            let sig = if has_traversable_spread {
                checker.resolve_first_class_callable_sig(&target, span, env)?
            } else {
                checker.specialize_first_class_callable_target_for_descriptor_call(
                    &target,
                    &args[1..],
                    span,
                    env,
                )?
            };
            checker.callable_sigs.insert(var_name.clone(), sig.clone());
            checker
                .closure_return_types
                .insert(var_name.clone(), sig.return_type.clone());
            let strict_sig = checker.first_class_prelude_strict_adapter_signature(&target, &sig);
            let desc = adapter_callback_desc(
                checker,
                &strict_sig,
                first_class_function_name(&target),
                "call_user_func() callback",
            );
            let ret_ty = checker.check_known_callable_call_by_value(
                strict_sig.as_ref().unwrap_or(&sig),
                &args[1..],
                span,
                env,
                &desc,
            )?;
            return Ok(ret_ty);
        }
        if let Some(target) = checker.callable_array_targets.get(var_name).cloned() {
            let sig = checker.resolve_first_class_callable_sig(&target, args[0].span, env)?;
            let ret_ty = checker.check_known_callable_call_by_value(
                &sig,
                &args[1..],
                span,
                env,
                &callback_desc,
            )?;
            return Ok(ret_ty);
        }
    }
    if let ExprKind::StringLiteral(cb_name) = &args[0].kind {
        if let Some(extern_name) = checker.canonical_extern_function_name_folded(cb_name) {
            let ret_ty =
                checker.check_extern_function_call(&extern_name, &args[1..], span, env)?;
            return Ok(ret_ty);
        }
        if let Some(builtin_name) = canonical_builtin_function_name(cb_name) {
            if let Some(ret_ty) =
                checker.check_builtin(&builtin_name, &args[1..], span, env)?
            {
                // Lowering resolves this literal callee to the same builtin and asks for its
                // result by span. Without the entry it falls back to the DECLARED return type,
                // which for a builtin whose result depends on its arguments is a different type
                // -- `call_user_func("array_slice", $assoc, 1, 2)` was refused outright for that
                // reason (issue #1092). Safe here, and in the two arms above for the same reason,
                // because the callee the checker resolved is the one lowering will resolve; it is
                // the runtime-opaque callee that must record nothing.
                checker
                    .first_class_builtin_call_types
                    .insert(span, ret_ty.clone());
                return Ok(ret_ty);
            }
        }
        let canonical_function_name = checker.canonical_function_name_folded(cb_name);
        let cb_name = canonical_function_name
            .clone()
            .unwrap_or_else(|| cb_name.clone());
        // A marked failed body is walked again before the descriptor promotion below
        // re-resolves the signature, so the promotion starts from the settled one.
        rewalk_marked_descriptor_call_target(checker, &cb_name, &args[1..], span, env)?;
        // A literal callee name is a DESCRIPTOR target: the invoker's tail collector may hand
        // this function a named entry, so its collector has to be compiled for the descriptor
        // container before its signature is read here.
        checker.promote_descriptor_variadic_container(cb_name.as_str())?;
        // A declared user function is specialized for these arguments, as `call_user_func(h(...),
        // …)` is: its untyped parameters otherwise still hold the `Int` placeholder, and
        // `call_user_func('h', "probe")` was refused "callback parameter $b expects Int, got Str".
        if checker.fn_decls.contains_key(cb_name.as_str()) {
            let target = CallableTarget::Function(Name::from(cb_name.clone()));
            let sig = checker.specialize_first_class_callable_target_for_descriptor_call(
                &target,
                &args[1..],
                span,
                env,
            )?;
            // `call_user_func()` never binds caller storage: a literal or other non-variable
            // reaches a by-reference parameter as a temporary copy and php only warns. Only a
            // spread keeps the by-reference-spread rules.
            if args[1..].iter().any(|arg| matches!(arg.kind, ExprKind::Spread(_))) {
                return checker.check_known_callable_call_allowing_by_ref_spread(
                    &sig,
                    &args[1..],
                    span,
                    env,
                    "call_user_func() callback",
                );
            }
            // A prelude function php implements internally (`setlocale()`) keeps its contract
            // types under the caller's `strict_types`, like a direct call.
            let strict_sig =
                checker.prelude_strict_adapter_signature(Some(&cb_name), None, None, &sig);
            let desc = adapter_callback_desc(
                checker,
                &strict_sig,
                Some(cb_name.as_str()),
                "call_user_func() callback",
            );
            return checker.check_known_callable_call_by_value(
                strict_sig.as_ref().unwrap_or(&sig),
                &args[1..],
                span,
                env,
                &desc,
            );
        }
        if let Some(sig) = checker.functions.get(cb_name.as_str()).cloned() {
            let strict_sig =
                checker.prelude_strict_adapter_signature(Some(&cb_name), None, None, &sig);
            let desc = adapter_callback_desc(
                checker,
                &strict_sig,
                Some(cb_name.as_str()),
                "call_user_func() callback",
            );
            let ret_ty = checker.check_known_callable_call_by_value(
                strict_sig.as_ref().unwrap_or(&sig),
                &args[1..],
                span,
                env,
                &desc,
            )?;
            return Ok(ret_ty);
        }
        let has_only_positional_arguments = args[1..].iter().all(|arg| {
            !matches!(
                arg.kind,
                ExprKind::NamedArg { .. } | ExprKind::Spread(_)
            )
        });
        if canonical_function_name.is_none()
            && checker.eval_barrier_active
            && !cb_name.contains("::")
            && has_only_positional_arguments
        {
            // `eval()` may publish a free function after static declaration collection. The EIR
            // lowering owns this exact string-literal shape through `EvalFunctionCall`; keep the
            // callback runtime-opaque while preserving conservative by-reference aliasing.
            checker.record_unresolved_callee_argument_aliases(&args[1..]);
            return Ok(PhpType::Mixed);
        }
        let target = CallableTarget::Function(Name::from(cb_name.clone()));
        let sig = checker.resolve_first_class_callable_sig(&target, span, env)?;
        let ret_ty = checker.check_known_callable_call_by_value(
            &sig,
            &args[1..],
            span,
            env,
            &callback_desc,
        )?;
        return Ok(ret_ty);
    }
    if let Some(ret_ty) =
        check_object_or_array_callable_call(
            checker,
            &args[0],
            &args[1..],
            span,
            env,
            true,
            true,
            has_traversable_spread,
        )?
    {
        return Ok(ret_ty);
    }
    if let Some(sig) = checker.resolve_expr_callable_sig(&args[0], env)? {
        let ret_ty = checker.check_known_callable_call_by_value(
            &sig,
            &args[1..],
            span,
            env,
            &callback_desc,
        )?;
        return Ok(ret_ty);
    }
    let callback_ty = checker.infer_type(&args[0], env)?;
    if callback_ty == PhpType::Str {
        // The callee is a runtime string. `$cls::m($a)` and `$obj->$m($a)` desugar to this shape
        // (see the `DoubleColon` arm of the Pratt parser), and a by-reference parameter behind it
        // would alias the local, so the arguments lose kill/retype eligibility.
        checker.record_unresolved_callee_argument_aliases(&args[1..]);
        for arg in &args[1..] {
            checker.infer_descriptor_call_arg_type(arg, env)?;
        }
        return Ok(PhpType::Mixed);
    }
    if matches!(callback_ty, PhpType::Callable | PhpType::DeclaredCallable | PhpType::Mixed | PhpType::Union(_)) {
        // A Mixed/Union callback — e.g. a callable stored in an untyped property
        // and read back boxed — is validated at runtime: the `Op::ExprCall`
        // lowering unboxes it and dispatches by tag (string name, closure, or
        // array), matching PHP's runtime callable check. The concrete callee
        // return type is not statically known, so the call yields Mixed.
        checker.record_unresolved_callee_argument_aliases(&args[1..]);
        for arg in &args[1..] {
            checker.infer_descriptor_call_arg_type(arg, env)?;
        }
        return Ok(PhpType::Mixed);
    }
    Err(CompileError::new(
        args[0].span,
        &format!("{name}() callback must be callable"),
    ))
}

/// Type-checks `function_exists`: infers the argument and, for a string-literal function
/// name, forces resolution of a matching not-yet-instantiated declaration or variant group.
///
/// The argument must be a string: a literal name const-folds at codegen, while any other
/// `string` expression lowers to a baked case-insensitive membership test over the same set of
/// declared functions. A non-string argument is rejected here — with a proper source-located
/// diagnostic rather than a backend-internal message — because the lowering has no runtime
/// string conversion.
pub(crate) fn check_function_exists(
    checker: &mut Checker,
    args: &[Expr],
    span: crate::span::Span,
    env: &TypeEnv,
) -> Result<PhpType, CompileError> {
    let function_ty = checker.infer_type(&args[0], env)?;
    if !matches!(args[0].kind, ExprKind::StringLiteral(_))
        && !function_exists_argument_reaches_lookup_as_string(&function_ty)
    {
        return Err(CompileError::new(
            span,
            "function_exists() first argument must be a string in AOT mode",
        ));
    }
    if let ExprKind::StringLiteral(cb_name) = &args[0].kind {
        let cb_name = cb_name.trim_start_matches('\\');
        let cb_name = checker
            .canonical_function_name_folded(cb_name)
            .unwrap_or_else(|| cb_name.to_string());
        // The named function is resolved here, but as an UNCALLED function: asking whether it
        // exists is not a call, so no argument type may be invented for it. This used to check a
        // fabricated call passing `0` for every parameter, and that `int` became the parameter
        // type of any function nothing else called — Laravel's
        // `if (! function_exists('lazy')) { function lazy($class, …) { … } }` then handed `int` to
        // a `Closure` parameter and the build was refused. An undeclared parameter is `mixed`
        // until a real call site specializes it, exactly as at the end of the pass.
        //
        // Errors stay unreported here, as before: a guarded polyfill for a function this build
        // already provides is dead code, and its body is checked for real only if something
        // calls it.
        if checker.fn_decls.contains_key(cb_name.as_str())
            && !checker.functions.contains_key(cb_name.as_str())
        {
            let _ = checker.resolve_uncalled_function(&cb_name);
        } else if checker.function_variant_groups.contains_key(cb_name.as_str())
            && !checker.functions.contains_key(cb_name.as_str())
        {
            let _ = checker.resolve_uncalled_function_variant_group(&cb_name, span);
        }
    }
    Ok(PhpType::Bool)
}

/// Returns contextual callback argument types for `array_filter()` based on a static mode.
///
/// Dynamic modes keep both contextual slots opaque; runtime binding decides the actual arity.
/// Other literal integers use value-only context, with validation delegated to the PHP profile.
pub(crate) fn array_filter_callback_arg_types(
    arr_ty: &PhpType,
    mode_arg: Option<&Expr>,
) -> Vec<PhpType> {
    let elem_ty = array_element_type(arr_ty);
    match mode_arg.and_then(static_array_filter_mode_value) {
        Some(1) => vec![elem_ty, array_key_type(arr_ty)],
        Some(2) => vec![array_key_type(arr_ty)],
        None if mode_arg.is_some() => vec![PhpType::Mixed, PhpType::Mixed],
        _ => vec![elem_ty],
    }
}

/// Returns the contextual callback parameter types for `array_walk()`/`array_walk_recursive()`.
///
/// PHP always invokes the callback as `callback($value, $key)`, but declaring only the value
/// parameter is legal and common. The key slot is therefore added only when the callback has a
/// known two-parameter contract, so a one-parameter callback keeps passing arity validation while
/// `function ($v, $k)` gets its key typed from the array.
///
/// `extra_arg` is the type of the optional third argument. When the caller supplies one, php
/// passes the callback THREE arguments -- value, key, extra -- whatever the callback declares.
pub(crate) fn array_walk_callback_arg_types(
    checker: &Checker,
    arr_ty: &PhpType,
    callback: &Expr,
    extra_arg: Option<PhpType>,
    recursive: bool,
    env: &TypeEnv,
) -> Vec<PhpType> {
    let (elem_ty, key_ty) = if recursive {
        array_walk_recursive_leaf_types(arr_ty)
    } else {
        (array_element_type(arr_ty), array_key_type(arr_ty))
    };
    if let Some(extra) = extra_arg {
        return vec![elem_ty, key_ty, extra];
    }
    if callback_declares_at_least_two_params(checker, callback, env) {
        vec![elem_ty, key_ty]
    } else if matches!(&callback.kind, ExprKind::Closure { params, .. } if params.is_empty()) {
        // PHP passes the value/key, but a zero-parameter closure ignores them; invoking it with
        // no arguments keeps the compiler's surplus-argument rule out of the way.
        Vec::new()
    } else {
        vec![elem_ty]
    }
}

/// Reports whether a callback expression is a closure literal declaring two or more parameters.
///
/// Literal closures and already-resolved callable variables expose their declared arity. Other
/// runtime-selected shapes keep the single-parameter contract the checker can prove here.
fn callback_declares_at_least_two_params(
    checker: &Checker,
    callback: &Expr,
    env: &TypeEnv,
) -> bool {
    match &callback.kind {
        ExprKind::Closure { params, .. } => params.len() >= 2,
        ExprKind::Variable(name) => checker
            .callable_sigs
            .get(name)
            .is_some_and(callback_signature_accepts_walk_key),
        ExprKind::StringLiteral(name) => user_callback_accepts_walk_key(checker, name),
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            user_callback_accepts_walk_key(checker, name.as_str())
        }
        ExprKind::FirstClassCallable(target) => first_class_method_signature(checker, target, env)
            .is_some_and(callback_signature_accepts_walk_key),
        ExprKind::Assignment { value, .. } => {
            callback_declares_at_least_two_params(checker, value, env)
        }
        _ => false,
    }
}

/// Reports whether a named user callback consumes the walk key, ignoring ASCII case.
fn user_callback_accepts_walk_key(checker: &Checker, name: &str) -> bool {
    let canonical = checker
        .canonical_function_name_folded(name)
        .unwrap_or_else(|| name.trim_start_matches('\\').to_string());
    checker
        .functions
        .get(canonical.as_str())
        .is_some_and(callback_signature_accepts_walk_key)
        || checker
            .fn_decls
            .get(canonical.as_str())
            .is_some_and(|decl| decl.params.len() >= 2 || decl.variadic.is_some())
}

/// Reports whether the callback assigns through its first parameter.
fn callback_first_param_is_by_ref(checker: &Checker, callback: &Expr, env: &TypeEnv) -> bool {
    match &callback.kind {
        ExprKind::Closure { params, .. } => {
            params.first().is_some_and(|(_, _, _, by_ref)| *by_ref)
        }
        ExprKind::StringLiteral(name) => user_callback_first_param_is_by_ref(checker, name),
        ExprKind::FirstClassCallable(CallableTarget::Function(name)) => {
            user_callback_first_param_is_by_ref(checker, name.as_str())
        }
        ExprKind::FirstClassCallable(target) => first_class_method_signature(checker, target, env)
            .is_some_and(|sig| sig.ref_params.first().copied().unwrap_or(false)),
        ExprKind::Variable(name) => checker
            .callable_sigs
            .get(name)
            .is_some_and(|sig| sig.ref_params.first().copied().unwrap_or(false)),
        _ => false,
    }
}

/// Returns the method signature of a static or instance first-class callable.
fn first_class_method_signature<'a>(
    checker: &'a Checker,
    target: &CallableTarget,
    env: &TypeEnv,
) -> Option<&'a FunctionSig> {
    match target {
        CallableTarget::StaticMethod { receiver, method } => {
            let StaticReceiver::Named(class_name) = receiver else {
                return None;
            };
            class_method_signature(checker, class_name.as_str(), method, true)
        }
        CallableTarget::Method { object, method } => {
            let ExprKind::Variable(name) = &object.kind else {
                return None;
            };
            let PhpType::Object(class_name) = env.get(name)?.codegen_repr() else {
                return None;
            };
            class_method_signature(checker, &class_name, method, false)
        }
        CallableTarget::Function(_) => None,
    }
}

/// Looks up a class method, preferring static methods for `Class::method(...)`.
fn class_method_signature<'a>(
    checker: &'a Checker,
    class_name: &str,
    method: &str,
    prefer_static: bool,
) -> Option<&'a FunctionSig> {
    let requested = class_name.trim_start_matches('\\');
    let class_info = checker.classes.get(requested).or_else(|| {
        let folded = php_symbol_key(requested);
        checker
            .classes
            .iter()
            .find(|(name, _)| php_symbol_key(name) == folded)
            .map(|(_, info)| info)
    })?;
    let method_key = php_symbol_key(method);
    if prefer_static {
        class_info
            .static_methods
            .get(&method_key)
            .or_else(|| class_info.methods.get(&method_key))
    } else {
        class_info
            .methods
            .get(&method_key)
            .or_else(|| class_info.static_methods.get(&method_key))
    }
}

/// Reports whether a named user function assigns through its first parameter.
fn user_callback_first_param_is_by_ref(checker: &Checker, name: &str) -> bool {
    let canonical = checker
        .canonical_function_name_folded(name)
        .unwrap_or_else(|| name.trim_start_matches('\\').to_string());
    checker
        .functions
        .get(canonical.as_str())
        .is_some_and(|sig| sig.ref_params.first().copied().unwrap_or(false))
        || checker
            .fn_decls
            .get(canonical.as_str())
            .is_some_and(|decl| decl.ref_params.first().copied().unwrap_or(false))
}

/// Reports whether a resolved callable signature can consume the walk key argument.
fn callback_signature_accepts_walk_key(sig: &FunctionSig) -> bool {
    sig.params.len() >= 2 || sig.variadic.is_some()
}

/// Returns a compile-time `array_filter()` mode value for integer literals and predefined constants.
fn static_array_filter_mode_value(expr: &Expr) -> Option<i64> {
    match &expr.kind {
        ExprKind::IntLiteral(value) => Some(*value),
        ExprKind::ConstRef(name) => {
            crate::types::predefined_constants::int_constant_value(name.as_str())
        }
        _ => None,
    }
}


/// Returns whether a `function_exists()` argument reaches the lookup as a string.
///
/// The membership test the backend bakes needs a real string, and the only conversion available
/// at a builtin argument boundary is the one `coerce_scalar_arg_to_param_storage` emits for a
/// `string` parameter: it converts a BOXED source — `Mixed`, a tagged scalar, or a union — and
/// leaves every concrete representation alone. This predicate lists exactly those sources, so the
/// checker accepts precisely what the lowering can carry; widening it would trade this diagnostic
/// for `unsupported EIR backend feature` at codegen time.
///
/// Accepting the boxed sources is what real code needs: Symfony's `ControllerResolver` calls
/// `\function_exists($controller)` on a value it has just proved is neither an array nor an
/// object, and that value's static type is `mixed`.
fn function_exists_argument_reaches_lookup_as_string(ty: &PhpType) -> bool {
    matches!(
        ty.codegen_repr(),
        PhpType::Str | PhpType::Mixed | PhpType::TaggedScalar | PhpType::Union(_)
    )
}

/// Whether `label` names the callback of `array_walk()` or `array_walk_recursive()`.
fn is_array_walk_label(label: &str) -> bool {
    label.starts_with("array_walk")
}

/// Drops the walk's synthesized userdata argument when the callback declares fewer parameters,
/// as php does: a userland callee silently ignores surplus arguments.
fn walk_surplus_trimmed<'a>(
    label: &str,
    callback_args: &'a [Expr],
    sig: &crate::types::FunctionSig,
) -> &'a [Expr] {
    if is_array_walk_label(label) && sig.variadic.is_none() && callback_args.len() > sig.params.len() {
        &callback_args[..sig.params.len()]
    } else {
        callback_args
    }
}

/// Names the callee of a callback call whose signature is a prelude strict adapter
/// (`setlocale()`): php words its `TypeError` with the function (`setlocale(): Argument #2
/// ($locales) ...`), so the validation context carries that name, not the callback label.
fn adapter_callback_desc(
    checker: &Checker,
    strict_sig: &Option<FunctionSig>,
    function: Option<&str>,
    default: &str,
) -> String {
    match (strict_sig, function) {
        (Some(_), Some(name)) => format!(
            "Function '{}'",
            checker
                .canonical_function_name_folded(name)
                .unwrap_or_else(|| name.to_string())
        ),
        _ => default.to_string(),
    }
}

/// The function a first-class callable target names, if it names one.
fn first_class_function_name(target: &CallableTarget) -> Option<&str> {
    match target {
        CallableTarget::Function(name) => Some(name.as_str()),
        _ => None,
    }
}
