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
use super::array_union::eval_array_union_result;

/// Applies one already-evaluated binary operation with eval runtime semantics.
pub(in crate::interpreter) fn eval_binary_result(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    eval_reject_operand_types(op, left, right, context, values)?;
    match op {
        EvalBinOp::Add => {
            if eval_is_array_tag(values.type_tag(left)?) && eval_is_array_tag(values.type_tag(right)?) {
                return eval_array_union_result(left, right, context, values);
            }
            values.add(left, right)
        }
        EvalBinOp::Sub => values.sub(left, right),
        EvalBinOp::Mul => values.mul(left, right),
        EvalBinOp::Div => {
            let result = values.div(left, right)?;
            eval_numeric_result_or_throw(
                result, "DivisionByZeroError", "Division by zero", context, values,
            )
        }
        EvalBinOp::Mod => {
            let result = values.modulo(left, right)?;
            eval_numeric_result_or_throw(
                result, "DivisionByZeroError", "Modulo by zero", context, values,
            )
        }
        EvalBinOp::Pow => values.pow(left, right),
        EvalBinOp::BitAnd
        | EvalBinOp::BitOr
        | EvalBinOp::BitXor => values.bitwise_dispatch(op, left, right),
        EvalBinOp::ShiftLeft | EvalBinOp::ShiftRight => {
            let result = values.bitwise_dispatch(op, left, right)?;
            eval_numeric_result_or_throw(
                result, "ArithmeticError", "Bit shift by negative number", context, values,
            )
        }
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
        | EvalBinOp::GtEq => values.compare(op, left, right),
        EvalBinOp::Spaceship => values.spaceship(left, right),
        EvalBinOp::LogicalAnd | EvalBinOp::LogicalOr => Err(EvalStatus::UnsupportedConstruct),
    }
}

/// Throws `class` when a runtime numeric operation answered null instead of a number.
///
/// The runtime wrappers cannot raise: they report a zero divisor or a negative shift count as
/// null, after emitting the conversion diagnostics PHP emits before it throws. No division,
/// modulo or shift has a null result otherwise.
fn eval_numeric_result_or_throw(
    result: RuntimeCellHandle,
    class: &str,
    message: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if values.type_tag(result)? != EVAL_TAG_NULL {
        return Ok(result);
    }
    release_expr_result(result, context, values)?;
    eval_throw_builtin_exception(class, message, context, values)
}

/// Returns PHP's spelling of an arithmetic or bitwise operator, or `None` for the other ones.
fn eval_numeric_operator_symbol(op: EvalBinOp) -> Option<&'static str> {
    Some(match op {
        EvalBinOp::Add => "+",
        EvalBinOp::Sub => "-",
        EvalBinOp::Mul => "*",
        EvalBinOp::Div => "/",
        EvalBinOp::Mod => "%",
        EvalBinOp::Pow => "**",
        EvalBinOp::BitAnd => "&",
        EvalBinOp::BitOr => "|",
        EvalBinOp::BitXor => "^",
        EvalBinOp::ShiftLeft => "<<",
        EvalBinOp::ShiftRight => ">>",
        _ => return None,
    })
}

/// Throws PHP's `TypeError` for an array, object or resource operand of a numeric operator.
///
/// `array + array` is the union operator, and an internal class with its own operators (`GMP`,
/// `BcMath\Number`) keeps them.
fn eval_reject_operand_types(
    op: EvalBinOp,
    left: RuntimeCellHandle,
    right: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(symbol) = eval_numeric_operator_symbol(op) else {
        return Ok(());
    };
    let tags = [values.type_tag(left)?, values.type_tag(right)?];
    if !tags.into_iter().any(eval_tag_has_no_number) {
        return Ok(());
    }
    if op == EvalBinOp::Add
        && tags.into_iter().all(eval_is_array_tag)
    {
        return Ok(());
    }
    if runtime_ops::object_operators::has_operators(values, left)?
        || runtime_ops::object_operators::has_operators(values, right)?
    {
        return Ok(());
    }
    let left = eval_operand_type_name(left, context, values)?;
    let right = eval_operand_type_name(right, context, values)?;
    eval_throw_type_error(
        &format!("Unsupported operand types: {left} {symbol} {right}"),
        context,
        values,
    )
}

/// Throws PHP's `TypeError` for a unary `+` or `-` operand, which PHP multiplies by an int.
pub(in crate::interpreter) fn eval_reject_unary_operand_type(
    op: EvalUnaryOp,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if !matches!(op, EvalUnaryOp::Plus | EvalUnaryOp::Negate)
        || !eval_tag_has_no_number(values.type_tag(value)?)
        || runtime_ops::object_operators::has_operators(values, value)?
    {
        return Ok(());
    }
    let operand = eval_operand_type_name(value, context, values)?;
    eval_throw_type_error(
        &format!("Unsupported operand types: {operand} * int"),
        context,
        values,
    )
}

/// Returns whether a runtime tag names an array in either storage layout.
fn eval_is_array_tag(tag: u64) -> bool {
    matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC)
}

/// Returns whether PHP refuses to convert a value of this runtime tag to a number.
fn eval_tag_has_no_number(tag: u64) -> bool {
    matches!(
        tag,
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC | EVAL_TAG_OBJECT | EVAL_TAG_RESOURCE | EVAL_TAG_CALLABLE
    )
}

/// Names an operand type the way PHP's operator `TypeError` does, with one name for booleans.
fn eval_operand_type_name(
    value: RuntimeCellHandle,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    if values.type_tag(value)? == EVAL_TAG_BOOL {
        return Ok("bool".to_string());
    }
    eval_given_type_name(value, context, values)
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
