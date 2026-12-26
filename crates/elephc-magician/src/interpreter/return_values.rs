//! Purpose:
//! Enforces declared eval function and method return values at runtime.
//! This keeps return-value checks separate from argument binding and statement dispatch.
//!
//! Called from:
//! - `crate::interpreter::dynamic_functions`
//! - `crate::interpreter::statements`
//!
//! Key details:
//! - `self` resolves to the declaring owner, while `static` resolves to the called class.
//! - Return values use weak scalar coercions like parameter binding, with dedicated handling for `void` and `never`.

use super::*;

/// Applies one declared function or method return type to a completed control result.
pub(in crate::interpreter) fn eval_declared_return_control_value(
    callee: &str,
    return_type: Option<&EvalParameterType>,
    return_owner: Option<&str>,
    called_class_name: Option<&str>,
    control: EvalControl,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match control {
        EvalControl::None | EvalControl::ReturnVoid => {
            let result = if matches!(control, EvalControl::None) { eval_declared_implicit_return_value(return_type, values) }
                else { eval_declared_void_return_value(return_type, values) };
            if result == Err(EvalStatus::RuntimeFatal) && context.current_function().is_some_and(|name| name.contains('<')) {
                return eval_throw_type_error("Missing return value for specialized return type", context, values);
            }
            match (return_type, result) {
                (Some(return_type), Err(EvalStatus::RuntimeFatal)) if matches!(control, EvalControl::None) => {
                    eval_throw_missing_return_error(
                        callee, return_type, return_owner, called_class_name, context, values,
                    )
                }
                (_, result) => result,
            }
        }
        EvalControl::Return(value) => {
            let result = eval_declared_explicit_return_value(
                callee,
                return_type,
                return_owner,
                called_class_name,
                value,
                context,
                values,
            );
            finish_declared_return_value(value, result, context, values)
        }
        EvalControl::Throw(result) => {
            let thrown = if result.is_borrowed() { values.retain(result)? } else { result };
            context.set_pending_throw(thrown);
            Err(EvalStatus::UncaughtThrowable)
        }
        EvalControl::Break | EvalControl::Continue | EvalControl::Goto(_) => {
            Err(EvalStatus::UnsupportedConstruct)
        }
    }
}

/// Raises PHP's `TypeError` for a body that ends without the value its return type requires.
fn eval_throw_missing_return_error<T>(
    callee: &str,
    return_type: &EvalParameterType,
    return_owner: Option<&str>,
    called_class_name: Option<&str>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    let callee = eval_boundary_callable_label(callee, context);
    let message = if eval_declared_return_type_is_never(return_type) {
        let kind = if callee.contains("::") { "method" } else { "function" };
        format!("{callee}(): never-returning {kind} must not implicitly return")
    } else {
        let expected =
            eval_boundary_type_label(return_type, return_owner, called_class_name, context)?;
        format!("{callee}(): Return value must be of type {expected}, none returned")
    };
    eval_throw_type_error(&message, context, values)
}

/// Applies a registered native/AOT return type to an already materialized result.
pub(in crate::interpreter) fn eval_declared_native_return_value(
    callee: Option<&str>,
    return_type: Option<&EvalParameterType>,
    return_owner: Option<&str>,
    called_class_name: Option<&str>,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let result = (|| {
        let Some(return_type) = return_type else {
            return Ok(value);
        };
        if eval_declared_return_type_is_void(return_type) {
            return if values.type_tag(value)? == EVAL_TAG_NULL {
                Ok(value)
            } else {
                Err(EvalStatus::RuntimeFatal)
            };
        }
        if eval_declared_return_type_is_never(return_type) {
            return Err(EvalStatus::RuntimeFatal);
        }
        eval_declared_return_value(
            callee, false, return_type, return_owner, called_class_name, value, context, values,
        )
    })();
    finish_declared_return_value(value, result, context, values)
}

/// Consumes an owned return cell when type validation rejects it or replaces it with a coerced value.
fn finish_declared_return_value(
    original: RuntimeCellHandle,
    result: Result<RuntimeCellHandle, EvalStatus>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !matches!(&result, Ok(value) if *value == original) {
        if let Err(status) = eval_release_value(context, values, original) {
            if let Ok(coerced) = result {
                eval_release_value(context, values, coerced)?;
            }
            return Err(status);
        }
    }
    result
}

/// Materializes an implicit return according to the declared return type.
fn eval_declared_implicit_return_value(
    return_type: Option<&EvalParameterType>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(return_type) = return_type else {
        return values.null();
    };
    if eval_declared_return_type_is_void(return_type) {
        return values.null();
    }
    Err(EvalStatus::RuntimeFatal)
}

/// Materializes `return;` according to the declared return type.
fn eval_declared_void_return_value(
    return_type: Option<&EvalParameterType>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(return_type) = return_type else {
        return values.null();
    };
    if eval_declared_return_type_is_void(return_type) {
        return values.null();
    }
    Err(EvalStatus::RuntimeFatal)
}

/// Validates or coerces an explicit returned value according to a declared return type.
fn eval_declared_explicit_return_value(
    callee: &str,
    return_type: Option<&EvalParameterType>,
    return_owner: Option<&str>,
    called_class_name: Option<&str>,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(return_type) = return_type else {
        return Ok(value);
    };
    if eval_declared_return_type_is_void(return_type)
        || eval_declared_return_type_is_never(return_type)
    {
        return Err(EvalStatus::RuntimeFatal);
    }
    if eval_nonnull_object_boundary(return_type) && values.type_tag(value)? == EVAL_TAG_NULL {
        let expected = eval_null_boundary_type_label(return_type, return_owner, called_class_name, context)?;
        let callee = eval_boundary_callable_label(callee, context);
        return eval_throw_type_error(&format!("{callee}(): Return value must be of type {expected}, null returned"), context, values);
    }
    eval_declared_return_value(
        Some(callee),
        context.strict_types(),
        return_type,
        return_owner,
        called_class_name,
        value,
        context,
        values,
    )
}

/// Applies a non-void declared return type to one returned runtime value.
///
/// `strict` selects PHP's strict return rules; compiled AOT callables pass `false` because
/// their declared return values are already checked when the host is compiled.
fn eval_declared_return_value(
    callee: Option<&str>,
    strict: bool,
    return_type: &EvalParameterType,
    return_owner: Option<&str>,
    called_class_name: Option<&str>,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if eval_declared_return_type_accepts_exact(
        return_type,
        return_owner,
        called_class_name,
        value,
        context,
        values,
    )? {
        return Ok(value);
    }
    if return_type.is_intersection()
        && context.current_function().is_some_and(|name| name.contains('<'))
    {
        return eval_throw_type_error("Return value does not satisfy the specialized intersection type", context, values);
    }
    if strict {
        // A strict fragment allows only exact return types plus int-to-float widening.
        if values.type_tag(value)? == EVAL_TAG_INT
            && return_type
                .variants()
                .iter()
                .any(|variant| matches!(variant, EvalParameterTypeVariant::Float))
        {
            return values.cast_float(value);
        }
    } else if !return_type.is_intersection() {
        for variant in return_type.variants() {
            if let Some(coerced) =
                eval_method_parameter_scalar_coercion(return_type, variant, value, context, values)?
            {
                return Ok(coerced);
            }
        }
    }
    if return_type.variants().iter().any(|ty| matches!(ty, EvalParameterTypeVariant::Generic(_)))
        || context.current_function().is_some_and(|name| name.contains('<')) {
        return eval_throw_type_error(&format!("Return value does not satisfy {}", crate::eval_ir::generic_type(return_type)), context, values);
    }
    let Some(callee) = callee else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_throw_return_type_error(
        callee, return_owner, called_class_name, return_type, value, context, values,
    )
}

/// Returns whether a value already satisfies one declared return type.
fn eval_declared_return_type_accepts_exact(
    return_type: &EvalParameterType,
    return_owner: Option<&str>,
    called_class_name: Option<&str>,
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let tag = values.type_tag(value)?;
    if tag == EVAL_TAG_NULL && eval_declared_return_type_allows_null(return_type) {
        return Ok(true);
    }
    if return_type.is_intersection() {
        for variant in return_type.variants() {
            if !eval_declared_return_variant_accepts_exact(
                variant,
                return_owner,
                called_class_name,
                value,
                tag,
                context,
                values,
            )? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    for variant in return_type.variants() {
        if eval_declared_return_variant_accepts_exact(
            variant,
            return_owner,
            called_class_name,
            value,
            tag,
            context,
            values,
        )? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Returns whether one non-null return type atom accepts a runtime value exactly.
fn eval_declared_return_variant_accepts_exact(
    variant: &EvalParameterTypeVariant,
    return_owner: Option<&str>,
    called_class_name: Option<&str>,
    value: RuntimeCellHandle,
    tag: u64,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    match variant {
        EvalParameterTypeVariant::Generic(ty) => generic_value_accepts(ty, value, context, values),
        EvalParameterTypeVariant::Array => Ok(matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC)),
        EvalParameterTypeVariant::Bool => Ok(tag == EVAL_TAG_BOOL),
        EvalParameterTypeVariant::Callable => Ok(matches!(
            tag,
            EVAL_TAG_STRING | EVAL_TAG_ARRAY | EVAL_TAG_ASSOC | EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE
        )),
        EvalParameterTypeVariant::Class(class_name) => eval_declared_return_class_accepts(
            value,
            tag,
            class_name,
            return_owner,
            called_class_name,
            context,
            values,
        ),
        EvalParameterTypeVariant::Float => Ok(tag == EVAL_TAG_FLOAT),
        EvalParameterTypeVariant::Int => Ok(tag == EVAL_TAG_INT),
        EvalParameterTypeVariant::Iterable => {
            if matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
                return Ok(true);
            }
            if eval_declared_return_class_accepts(
                value,
                tag,
                "Traversable",
                return_owner,
                called_class_name,
                context,
                values,
            )? {
                return Ok(true);
            }
            eval_declared_return_class_accepts(
                value,
                tag,
                "Iterator",
                return_owner,
                called_class_name,
                context,
                values,
            )
        }
        EvalParameterTypeVariant::Mixed => Ok(true),
        EvalParameterTypeVariant::Never | EvalParameterTypeVariant::Void => Ok(false),
        EvalParameterTypeVariant::Object => Ok(matches!(tag, EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE)),
        EvalParameterTypeVariant::String => Ok(tag == EVAL_TAG_STRING),
    }
}

/// Returns whether an object value satisfies one class-like declared return target.
fn eval_declared_return_class_accepts(
    value: RuntimeCellHandle,
    tag: u64,
    class_name: &str,
    return_owner: Option<&str>,
    called_class_name: Option<&str>,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if !matches!(tag, EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE) {
        return Ok(false);
    }
    let target = eval_declared_return_runtime_class_name(
        class_name,
        return_owner,
        called_class_name,
        context,
    )?;
    if tag == EVAL_TAG_CALLABLE {
        return Ok(target.eq_ignore_ascii_case("Closure"));
    }
    let identity = values.object_identity(value)?;
    if let Some(class) = context.dynamic_object_class(identity) {
        return Ok(eval_declared_dynamic_object_is_a(
            class.name(),
            &target,
            context,
        ));
    }
    if values.object_is_a(value, &target, false)? {
        return Ok(true);
    }
    if target.eq_ignore_ascii_case("Traversable") {
        return Ok(values.object_is_a(value, "Iterator", false)?
            || values.object_is_a(value, "IteratorAggregate", false)?);
    }
    Ok(false)
}

/// Returns whether one eval-created object class satisfies a declared return target.
fn eval_declared_dynamic_object_is_a(
    class_name: &str,
    target: &str,
    context: &ElephcEvalContext,
) -> bool {
    if context.class_is_a(class_name, target, false) {
        return true;
    }
    target.eq_ignore_ascii_case("Traversable")
        && (context.class_is_a(class_name, "Iterator", false)
            || context.class_is_a(class_name, "IteratorAggregate", false))
}

/// Resolves class keywords and aliases in a declared return type atom.
pub(in crate::interpreter) fn eval_declared_return_runtime_class_name(
    class_name: &str,
    return_owner: Option<&str>,
    called_class_name: Option<&str>,
    context: &ElephcEvalContext,
) -> Result<String, EvalStatus> {
    match class_name
        .trim_start_matches('\\')
        .to_ascii_lowercase()
        .as_str()
    {
        "self" => return_owner
            .map(|owner| owner.trim_start_matches('\\').to_string())
            .ok_or(EvalStatus::RuntimeFatal),
        "static" => called_class_name
            .or(return_owner)
            .map(|owner| owner.trim_start_matches('\\').to_string())
            .ok_or(EvalStatus::RuntimeFatal),
        "parent" => {
            let owner = return_owner.ok_or(EvalStatus::RuntimeFatal)?;
            context
                .class(owner)
                .and_then(EvalClass::parent)
                .map(|parent| parent.trim_start_matches('\\').to_string())
                .ok_or(EvalStatus::RuntimeFatal)
        }
        _ => Ok(context
            .resolve_class_like_name(class_name)
            .unwrap_or_else(|| class_name.trim_start_matches('\\').to_string())),
    }
}

/// Returns whether a declared return type can accept PHP null.
fn eval_declared_return_type_allows_null(return_type: &EvalParameterType) -> bool {
    return_type.allows_null()
        || (!return_type.is_intersection()
            && return_type
                .variants()
                .iter()
                .any(|variant| matches!(variant, EvalParameterTypeVariant::Mixed)))
}

/// Returns whether a declared return type is exactly PHP `never`.
fn eval_declared_return_type_is_never(return_type: &EvalParameterType) -> bool {
    !return_type.allows_null()
        && !return_type.is_intersection()
        && matches!(return_type.variants(), [EvalParameterTypeVariant::Never])
}

/// Returns whether a declared return type is exactly PHP `void`.
fn eval_declared_return_type_is_void(return_type: &EvalParameterType) -> bool {
    !return_type.allows_null()
        && !return_type.is_intersection()
        && matches!(return_type.variants(), [EvalParameterTypeVariant::Void])
}
