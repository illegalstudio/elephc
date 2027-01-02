//! Purpose:
//! Shared evaluated-expression helpers for operators, class names, closures, and match.
//!
//! Called from:
//! - `crate::interpreter::expressions::eval_expr()`.
//!
//! Key details:
//! - Helpers operate after the parent evaluator has selected the expression shape
//!   and preserve PHP runtime conversion, class-alias, and closure-capture rules.

use super::*;

/// Applies one already-evaluated binary operation with eval runtime semantics.
pub(in crate::interpreter) fn eval_binary_result(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match op {
        EvalBinOp::Add => values.add(left, right),
        EvalBinOp::Sub => values.sub(left, right),
        EvalBinOp::Mul => values.mul(left, right),
        EvalBinOp::Div => values.div(left, right),
        EvalBinOp::Mod => values.modulo(left, right),
        EvalBinOp::Pow => values.pow(left, right),
        EvalBinOp::BitAnd
        | EvalBinOp::BitOr
        | EvalBinOp::BitXor
        | EvalBinOp::ShiftLeft
        | EvalBinOp::ShiftRight => values.bitwise_dispatch(op, left, right),
        EvalBinOp::Concat => eval_concat_result(left, right, context, values),
        EvalBinOp::LogicalXor => {
            let left_truthy = values.truthy(left)?;
            let right_truthy = values.truthy(right)?;
            values.bool_value(left_truthy ^ right_truthy)
        }
        EvalBinOp::LooseEq
        | EvalBinOp::LooseNotEq
        | EvalBinOp::StrictEq
        | EvalBinOp::StrictNotEq
        | EvalBinOp::Lt
        | EvalBinOp::LtEq
        | EvalBinOp::Gt
        | EvalBinOp::GtEq
        | EvalBinOp::Spaceship => eval_comparison_result(op, left, right, context, values),
        EvalBinOp::LogicalAnd | EvalBinOp::LogicalOr => Err(EvalStatus::UnsupportedConstruct),
    }
}

/// Compares two borrowed values, first converting an object that PHP compares with a string.
///
/// The interpreter runs `__toString()` itself, so an exception the method throws stays an
/// ordinary eval throw instead of unwinding out of the native comparison helper.
pub(in crate::interpreter) fn eval_comparison_result<V: RuntimeValueOps>(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_comparison_rereading(op, left, right, context, values, |_, _, _| Ok(None))
}

/// Returns whether a comparison can run PHP code that changes its other operand.
pub(in crate::interpreter) fn eval_comparison_reads_again(op: EvalBinOp) -> bool {
    matches!(
        op,
        EvalBinOp::LooseEq | EvalBinOp::LooseNotEq | EvalBinOp::Lt | EvalBinOp::LtEq
            | EvalBinOp::Gt | EvalBinOp::GtEq | EvalBinOp::Spaceship
    )
}

/// Applies [`eval_comparison_result`] to operands that may be plain variables.
///
/// As in PHP, a variable beside an object is read again after the object ran `__toString()` or
/// raised its number conversion notice. `reread` returns the current value of the left
/// (`true`) or right operand as a borrowed cell, or `None` for an operand that is not a variable.
pub(in crate::interpreter) fn eval_comparison_rereading<V: RuntimeValueOps>(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    reread: impl FnOnce(bool, &mut ElephcEvalContext, &mut V) -> Result<Option<RuntimeCellHandle>, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let strict = matches!(op, EvalBinOp::StrictEq | EvalBinOp::StrictNotEq);
    let (left_tag, right_tag) = (values.type_tag(left)?, values.type_tag(right)?);
    let number = |tag| tag == EVAL_TAG_INT || tag == EVAL_TAG_FLOAT;
    // A compiled closure converts to a number like any other object.
    let converts = |tag| tag == EVAL_TAG_OBJECT || tag == EVAL_TAG_CALLABLE;
    if !strict && ((converts(left_tag) && number(right_tag))
        || (number(left_tag) && converts(right_tag)))
    {
        return eval_object_number_comparison(op, left, right, context, values, reread);
    }
    let object = match (left_tag, right_tag) {
        (EVAL_TAG_OBJECT, EVAL_TAG_STRING) if !strict => Some(left),
        (EVAL_TAG_STRING, EVAL_TAG_OBJECT) if !strict => Some(right),
        _ => None,
    };
    let converted = match object {
        Some(object)
            if !super::super::runtime_ops::object_operators::has_comparison_handler(values, object)?
                && eval_object_has_to_string(object, context, values)? =>
        {
            Some(eval_string_context_value(object, context, values)?)
        }
        _ => None,
    };
    // The method may have changed a variable holding the string.
    let current = match converted {
        Some(_) => match reread(object == Some(right), context, values) {
            Ok(Some(value)) => values.retain(value).map(Some),
            other => other,
        },
        None => Ok(None),
    };
    let result = current.and_then(|current| {
        let operand = |value| match (Some(value) == object, converted, current) {
            (true, Some(converted), _) => converted,
            (false, _, Some(current)) => current,
            _ => value,
        };
        let (left, right) = (operand(left), operand(right));
        let result = eval_compare_cells(op, left, right, values);
        if let Some(current) = current {
            values.release(current)?;
        }
        result
    });
    let released = match converted {
        Some(converted) => release_expr_result(converted, context, values),
        None => Ok(()),
    };
    match (result, released) {
        (Ok(value), Err(status)) => {
            let _ = values.release(value);
            Err(status)
        }
        (result, _) => result,
    }
}

/// Orders or equates two cells through the native comparison helpers.
fn eval_compare_cells(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if op == EvalBinOp::Spaceship {
        values.spaceship(left, right)
    } else {
        values.compare(op, left, right)
    }
}

/// Compares an object with a number, reading a variable number again after the notice.
///
/// The native comparison raises the notice. When the handler changed the number, the one the
/// object converted to, of the number's former type, is compared with the new value.
fn eval_object_number_comparison<V: RuntimeValueOps>(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    reread: impl FnOnce(bool, &mut ElephcEvalContext, &mut V) -> Result<Option<RuntimeCellHandle>, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let object_is_left = matches!(values.type_tag(left)?, EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE);
    let (object, number) = if object_is_left { (left, right) } else { (right, left) };
    // An enum case converts to no number, so no handler runs for it.
    if values.type_tag(object)? == EVAL_TAG_OBJECT
        && (values.object_is_enum_case(object)?
            || super::super::runtime_ops::object_operators::has_comparison_handler(values, object)?)
    {
        return eval_compare_cells(op, left, right, values);
    }
    let number_tag = values.type_tag(number)?;
    let first = eval_compare_cells(op, left, right, values)?;
    let current = match reread(!object_is_left, context, values) {
        Ok(Some(current)) => current,
        Ok(None) => return Ok(first),
        Err(status) => {
            let _ = values.release(first);
            return Err(status);
        }
    };
    values.release(first)?;
    let current = values.retain(current)?;
    let one = if number_tag == EVAL_TAG_FLOAT { values.float(1.0) } else { values.int(1) };
    let result = one.and_then(|one| {
        let (left, right) = if object_is_left { (one, current) } else { (current, one) };
        let result = eval_compare_cells(op, left, right, values);
        values.release(one)?;
        result
    });
    values.release(current)?;
    result
}

/// Concatenates borrowed operands and releases any separate cells returned by object string hooks.
fn eval_concat_result(
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let left_string = eval_string_context_value(left, context, values)?;
    let right_string = match eval_string_context_value(right, context, values) {
        Ok(value) => value,
        Err(status) => {
            if left_string != left {
                let _ = release_expr_result(left_string, context, values);
            }
            return Err(status);
        }
    };
    let result = values.concat(left_string, right_string);
    let left_released = if left_string != left {
        release_expr_result(left_string, context, values)
    } else { Ok(()) };
    let right_released = if right_string != right {
        release_expr_result(right_string, context, values)
    } else { Ok(()) };
    match (result, left_released.and(right_released)) {
        (Err(status), _) => Err(status),
        (Ok(value), Err(status)) => {
            let _ = release_expr_result(value, context, values);
            Err(status)
        }
        (Ok(value), Ok(())) => Ok(value),
    }
}

/// Evaluates a runtime property or method name expression and returns its PHP string bytes as UTF-8.
pub(in crate::interpreter) fn eval_dynamic_member_name(
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let source = eval_owned_expr(expr, context, scope, values)?;
    let result = (|| {
        let value = eval_string_context_value(source, context, values)?;
        let bytes = values.string_bytes(value);
        let released = if value != source {
            release_expr_result(value, context, values)
        } else { Ok(()) };
        let bytes = bytes.and_then(|bytes| released.map(|()| bytes))?;
        String::from_utf8(bytes).map_err(|_| EvalStatus::RuntimeFatal)
    })();
    let released = eval_release_value(context, values, source);
    result.and_then(|result| released.map(|()| result))
}

/// Reads an array element or dispatches `ArrayAccess::offsetGet()` for objects.
pub(in crate::interpreter) fn eval_array_get_result(
    array: RuntimeCellHandle,
    index: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if values.type_tag(array)? != EVAL_TAG_OBJECT {
        if let Some(target) = eval_array_reference_key(index, values)?
            .and_then(|key| context.array_element_alias(array, &key).cloned())
        {
            return eval_reference_target_value(&target, context, values);
        }
        return values.array_get(array, index);
    }
    if !eval_array_access_object_matches(array, context, values)? {
        let class_name = eval_closure_bound_object_class_name(array, context, values)?;
        return eval_throw_error(&format!("Cannot use object of type {class_name} as array"), context, values);
    }
    if let Some(value) = super::super::runtime_ops::simplexml_properties::dimension(
        values, array, elephc_builtin_contract::ObjectDimension::Get, vec![index],
    )? { return Ok(value); }
    eval_method_call_result(array, "offsetGet", vec![index], context, values)
}

/// Returns whether an object value satisfies PHP's `ArrayAccess` interface.
pub(in crate::interpreter) fn eval_array_access_object_matches(
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if dynamic_object_is_a(value, "SimpleXMLElement", false, context, values)?
        .map_or_else(|| values.object_is_a(value, "SimpleXMLElement", false), Ok)?
    { return Ok(true); }
    dynamic_object_is_a(value, "ArrayAccess", false, context, values)?
        .map_or_else(|| values.object_is_a(value, "ArrayAccess", false), Ok)
}

/// Evaluates one PHP scalar cast expression through the runtime conversion hooks.
pub(super) fn eval_cast_expr(
    target: &EvalCastType,
    expr: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_operands(&[expr], context, scope, values, |args, context, _, values| {
        eval_cast_value(target, args[0], context, values)
    })
}

/// Casts an evaluated operand through the same object adapters for both EvalIR consumers.
pub(in crate::interpreter) fn eval_cast_value(
    target: &EvalCastType,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match target {
        EvalCastType::Array => {
            if let Some(result) = super::super::runtime_ops::object_operators::numeric_cast(values, value, elephc_builtin_contract::ObjectCast::Array)? { return Ok(result); }
            values.cast_array(value)
        }
        EvalCastType::Int => {
            if let Some(result) = super::super::runtime_ops::object_operators::numeric_cast(values, value, elephc_builtin_contract::ObjectCast::Int)? { return Ok(result); }
            match eval_object_scalar_adapter(value, "__elephc_to_int", context, values)? {
                Some(value) => Ok(value),
                None => values.cast_int(value),
            }
        }
        EvalCastType::Float => {
            if let Some(result) = super::super::runtime_ops::object_operators::numeric_cast(values, value, elephc_builtin_contract::ObjectCast::Float)? { return Ok(result); }
            match eval_object_scalar_adapter(value, "__elephc_to_float", context, values)? {
                Some(value) => Ok(value),
                None => values.cast_float(value),
            }
        }
        EvalCastType::String => {
            let converted = eval_string_context_value(value, context, values)?;
            let result = values.cast_string(converted);
            if converted != value {
                finish_synthesized_method_arguments(result, [converted], context, values)
            } else { result }
        }
        EvalCastType::Bool => match eval_object_scalar_adapter(
            value,
            "__elephc_to_bool",
            context,
            values,
        )? {
            Some(value) => Ok(value),
            None => values.cast_bool(value),
        },
    }
}

/// Constructs an object after the target class name and constructor arguments have been evaluated.
pub(super) fn eval_new_object_result(
    class_name: &str,
    args: Vec<EvaluatedCallArg>,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let concrete = ensure_generic_class(class_name, Some(&args), "__construct", context, scope, values)?;
    let class_name = concrete.as_str();
    if let Some(object) =
        eval_reflection_owner_new_object(class_name, args.clone(), context, values)?
    {
        return Ok(object);
    }
    if let Some(class) = context.class(class_name).cloned() {
        return eval_dynamic_class_new_object(&class, args, context, scope, values);
    }
    // `CURLFile`/`CURLStringFile` DELIBERATELY FALL THROUGH to the native-class fallback
    // below, and that is the whole point rather than an oversight. They used to be
    // intercepted here alongside the curl multi/share interfaces, on a "TWO DISTINCT OBJECT
    // SPACES" argument that does not apply to them: unlike every other curl class, they are
    // PURE PHP DATA CLASSES wrapping no native handle at all
    // (`crate::curl_prelude`'s own comment above their declarations), so the real AOT class
    // an `elephc_curl`-linked program already carries works correctly inside `eval()` — its
    // properties read, its getters and setters dispatch, and
    // `crate::interpreter::builtins::curl::multipart` consumes exactly such an object when
    // it walks a `CURLOPT_POSTFIELDS` array. The interception existed only because that
    // walk did not, which made a constructible `CURLFile` a value nothing could use.
    let object = values.new_object(class_name)?;
    let result = eval_native_constructor_with_evaluated_args(
        class_name, object, args.clone(), context, values,
    );
    let mut released = Ok(());
    for arg in args {
        let cleanup = release_expr_result(arg.value, context, values);
        if released.is_ok() { released = cleanup; }
    }
    if let Err(err) = result.and(released) {
        let _ = values.release(object);
        return Err(err);
    }
    Ok(object)
}

/// Refuses `new Directory` before its arguments are evaluated, as php-src's
/// `get_constructor` handler does: only `dir()` builds a `Directory`. `ReflectionClass`'s
/// `newInstance()` and `newInstanceArgs()` reach the same refusal.
pub(in crate::interpreter) fn eval_refuse_directory_new(
    class_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if class_name.trim_start_matches('\\').eq_ignore_ascii_case("Directory")
        && context.class(class_name).is_none()
    {
        return eval_throw_error("Cannot directly construct Directory, use dir() instead", context, values);
    }
    Ok(())
}

/// Refuses `ReflectionClass::newInstance*()` of the compiled internal `Directory` as php-src does.
///
/// The arguments are already evaluated. Without any, the construction `Error` propagates; with
/// some, php-src's `newInstance*()` throws its `ReflectionException` for a class without a
/// constructor, with that `Error` as the previous throwable.
pub(in crate::interpreter) fn eval_refuse_directory_reflection_new(
    class_name: &str,
    has_arguments: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let refused = eval_refuse_directory_new(class_name, context, values);
    if !has_arguments || !matches!(refused, Err(EvalStatus::UncaughtThrowable)) {
        return refused;
    }
    let previous = context.take_pending_throw().ok_or(EvalStatus::RuntimeFatal)?;
    with_eval_value_lease(previous, context, values, |previous, context, values| {
        crate::interpreter::throwables::eval_throw_builtin_exception_with_previous(
            "ReflectionException",
            "Class Directory does not have a constructor, so you cannot pass any constructor arguments",
            Some(previous),
            context,
            values,
        )
    })
}

/// Resolves special class names used by `new` while preserving AOT fallback names.
pub(super) fn eval_new_object_class_name(
    class_name: &str,
    context: &ElephcEvalContext,
) -> Result<String, EvalStatus> {
    match class_name.to_ascii_lowercase().as_str() {
        "self" | "parent" | "static" => resolve_eval_static_class_name(class_name, context),
        _ => Ok(context
            .resolve_class_name(class_name)
            .unwrap_or_else(|| class_name.trim_start_matches('\\').to_string())),
    }
}

/// Resolves a runtime class-name value used by dynamic class operations.
pub(in crate::interpreter) fn eval_dynamic_class_name(
    class_name: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    match values.type_tag(class_name)? {
        EVAL_TAG_STRING => {
            let bytes = values.string_bytes(class_name)?;
            let class_name = String::from_utf8(bytes).map_err(|_| EvalStatus::RuntimeFatal)?;
            Ok(context
                .resolve_class_like_name(&class_name)
                .unwrap_or_else(|| class_name.trim_start_matches('\\').to_string()))
        }
        EVAL_TAG_OBJECT => eval_instanceof_object_target_name(class_name, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Returns the runtime class name for `$object::class` and rejects non-object dynamic receivers.
pub(super) fn eval_dynamic_class_name_fetch_result(
    class_name: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(class_name)?;
    if tag == EVAL_TAG_OBJECT {
        let class_name = eval_instanceof_object_target_name(class_name, context, values)?;
        return values.string(&class_name);
    }
    eval_throw_type_error(
        &format!(
            "Cannot use \"::class\" on {}",
            eval_class_name_fetch_type_error_name(tag)
        ),
        context,
        values,
    )
}

/// Returns PHP's type label for dynamic `::class` TypeError diagnostics.
fn eval_class_name_fetch_type_error_name(tag: u64) -> &'static str {
    match tag {
        EVAL_TAG_INT => "int",
        EVAL_TAG_FLOAT => "float",
        EVAL_TAG_STRING => "string",
        EVAL_TAG_BOOL => "bool",
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => "array",
        EVAL_TAG_RESOURCE => "resource",
        EVAL_TAG_NULL => "null",
        _ => "null",
    }
}

/// Evaluates PHP's `instanceof` operator over static and dynamic class targets.
pub(super) fn eval_instanceof_expr(
    value: &EvalExpr,
    target: &EvalInstanceOfTarget,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_operands(&[value], context, scope, values, |operands, context, scope, values| match target {
        EvalInstanceOfTarget::ClassName(class_name) => {
            let target_class = eval_instanceof_static_target_name(class_name, context)?;
            eval_instanceof_value_result(operands[0], &target_class, context, values)
        }
        EvalInstanceOfTarget::Expr(target) => {
            with_eval_operands(&[target], context, scope, values, |targets, context, _, values| {
                let target_class = eval_instanceof_dynamic_target_name(targets[0], context, values)?;
                eval_instanceof_value_result(operands[0], &target_class, context, values)
            })
        }
    })
}

/// Tests borrowed operands after evaluation has acquired their normal and exceptional leases.
fn eval_instanceof_value_result(
    value: RuntimeCellHandle, target_class: &str,
    context: &ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(value)?;
    let result = if tag == EVAL_TAG_CALLABLE && target_class.eq_ignore_ascii_case("Closure") {
        true
    } else if tag == EVAL_TAG_OBJECT {
        eval_instanceof_object_result(value, target_class, context, values)?
    } else { false };
    values.bool_value(result)
}

/// Resolves a static `instanceof` target according to eval class aliases and scope keywords.
fn eval_instanceof_static_target_name(
    class_name: &str,
    context: &ElephcEvalContext,
) -> Result<String, EvalStatus> {
    match class_name.to_ascii_lowercase().as_str() {
        "self" | "parent" | "static" => resolve_eval_static_class_name(class_name, context),
        _ => Ok(eval_instanceof_resolved_target_name(class_name, context)),
    }
}

/// Resolves a dynamic `instanceof` target cell to the PHP class name it represents.
fn eval_instanceof_dynamic_target_name(
    target: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    match values.type_tag(target)? {
        EVAL_TAG_STRING => {
            let target = eval_instanceof_string_target_name(target, values)?;
            Ok(eval_instanceof_resolved_target_name(&target, context))
        }
        EVAL_TAG_OBJECT => eval_instanceof_object_target_name(target, context, values),
        _ => Err(EvalStatus::RuntimeFatal),
    }
}

/// Reads and normalizes one string-valued dynamic `instanceof` target.
fn eval_instanceof_string_target_name(
    target: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let bytes = values.string_bytes(target)?;
    let target = String::from_utf8(bytes).map_err(|_| EvalStatus::RuntimeFatal)?;
    Ok(target.trim_start_matches('\\').to_string())
}

/// Reads the runtime class of an object-valued dynamic `instanceof` target.
fn eval_instanceof_object_target_name(
    target: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let identity = values.object_identity(target)?;
    if let Some(class) = context.dynamic_object_class(identity) {
        return Ok(class.name().to_string());
    }
    let class_name = values.object_class_name(target)?;
    let bytes = values.string_bytes(class_name);
    values.release(class_name)?;
    let class_name = String::from_utf8(bytes?).map_err(|_| EvalStatus::RuntimeFatal)?;
    Ok(class_name.trim_start_matches('\\').to_string())
}

/// Applies eval alias resolution to a target class name without requiring it to exist.
fn eval_instanceof_resolved_target_name(target: &str, context: &ElephcEvalContext) -> String {
    context
        .resolve_class_name(target)
        .unwrap_or_else(|| target.trim_start_matches('\\').to_string())
}

/// Tests one object cell against a resolved `instanceof` target class/interface name.
pub(super) fn eval_instanceof_object_result(
    value: RuntimeCellHandle,
    target_class: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    dynamic_object_is_a(value, target_class, false, context, values)?
        .map_or_else(|| values.object_is_a(value, target_class, false), Ok)
}

/// Evaluates a PHP `match` expression with strict comparison and lazy arm values.
pub(in crate::interpreter) fn eval_match_expr(
    subject: &EvalExpr,
    arms: &[EvalMatchArm],
    default: Option<&EvalExpr>,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
    _own_result: bool,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_operands(&[subject], context, scope, values, |args, context, scope, values| {
        for arm in arms {
            for pattern in &arm.patterns {
                let matched = with_eval_operands(&[pattern], context, scope, values, |patterns, _, _, values| {
                    values.compare(EvalBinOp::StrictEq, args[0], patterns[0])
                })?;
                let truthy = values.truthy(matched);
                let released = values.release(matched);
                let truthy = truthy?;
                released?;
                if truthy {
                    return eval_expr(&arm.value, context, scope, values);
                }
            }
        }
        default
            .map(|expr| eval_expr(expr, context, scope, values))
            .unwrap_or(Err(EvalStatus::RuntimeFatal))
    })
}
