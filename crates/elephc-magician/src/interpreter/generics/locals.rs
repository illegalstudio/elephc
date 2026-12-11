//! Purpose:
//! Enforces substituted generic contracts on explicitly typed local storage.
//!
//! Called from:
//! - Variable assignment and array mutation statements.
//!
//! Key details:
//! - Validation happens after operand evaluation and before storage mutation.
//! - A local declared exactly `int`, `float`, `string` or `bool` first converts the stored
//!   value with PHP's parameter rule, as compiled code does (`Checker::bind_declared_scalar_local`):
//!   coercive mode takes `"42"` for `int` (a lossy float with its deprecation),
//!   `declare(strict_types=1)` only widens an `int` to `float`. A value the rule refuses is
//!   left to the validation, which throws `TypeError: Typed local $t expects T`.

use super::*;

/// Collects contracts from a local alias group and its persistent shared storage.
pub(in crate::interpreter) fn generic_local_contracts(scope: &ElephcEvalScope, name: &str, context: &ElephcEvalContext) -> Vec<EvalParameterType> {
    let mut types = scope.local_type_contracts(name);
    if let Some(cell) = visible_scope_cell(context, scope, name) {
        for ty in context.local_reference_types(cell) {
            if !types.contains(&ty) { types.push(ty); }
        }
    }
    if let Some(global_name) = scope.global_alias_target(name) {
        if let Some(global) = context.global_scope_ptr().filter(|global| *global != scope as *const _ as *mut _) {
            if let Some(global) = unsafe { global.as_ref() } {
                for ty in global.local_type_contracts(global_name) { if !types.contains(&ty) { types.push(ty); } }
            }
        }
    }
    types
}

/// Obtains contracts for a whole variable reference before binding an untyped parameter or capture.
pub(in crate::interpreter) fn generic_reference_contracts(target: &EvalReferenceTarget, context: &ElephcEvalContext) -> Vec<EvalParameterType> {
    match target {
        EvalReferenceTarget::Variable { scope, name } => unsafe { scope.as_ref() }.map(|scope| generic_local_contracts(scope, name, context)).unwrap_or_default(),
        EvalReferenceTarget::Cell { cell } => context.local_reference_types(*cell),
        _ => Vec::new(),
    }
}

/// Enforces every contract on the destination before a whole-value replacement.
pub(in crate::interpreter) fn validate_generic_local_contracts(scope: &ElephcEvalScope, name: &str, value: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps) -> Result<(), EvalStatus> {
    for declared in generic_local_contracts(scope, name, context) { validate_generic_local(&declared, name, value, context, values)?; }
    Ok(())
}

/// Converts `value`, stored into a local declared `declared`, with the scalar parameter rule.
///
/// Returns `None` when `declared` is not exactly one non-nullable scalar, when the value is
/// already of that type, or when the rule refuses it; otherwise returns a new owned cell
/// holding the converted value, which the caller stores in place of `value`.
fn coerce_declared_scalar_local(
    declared: &EvalParameterType,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let [variant] = declared.variants() else { return Ok(None); };
    if declared.allows_null() || declared.is_intersection() {
        return Ok(None);
    }
    let tag = values.type_tag(value)?;
    let strict = context.strict_types();
    match variant {
        EvalParameterTypeVariant::Int if tag != EVAL_TAG_INT && !strict => {
            let integer = match tag {
                EVAL_TAG_BOOL => Some(eval_int_value(value, values)?),
                EVAL_TAG_FLOAT => {
                    let float = f64::from_bits(values.raw_value_word(value)?);
                    // Zend's `ZEND_DOUBLE_FITS_LONG`: NaN, INF and out-of-range floats refuse.
                    if float.is_finite() && float >= i64::MIN as f64 && float < -(i64::MIN as f64) {
                        Some(eval_int_value(value, values)?)
                    } else { None }
                }
                EVAL_TAG_STRING => match String::from_utf8(values.string_bytes(value)?) {
                    Ok(source) => eval_weak_text_int(&source, values)?,
                    Err(_) => None,
                },
                _ => None,
            };
            integer.map(|integer| values.int(integer)).transpose()
        }
        EvalParameterTypeVariant::Float if tag == EVAL_TAG_INT => values.cast_float(value).map(Some),
        // A numeric string in any PHP spelling (`" 1e3"`, `".5"`), unlike the legacy scan.
        EvalParameterTypeVariant::Float if tag == EVAL_TAG_STRING && !strict => {
            match numeric_text_float(&values.string_bytes(value)?) {
                Some(float) => values.float(float).map(Some),
                None => Ok(None),
            }
        }
        EvalParameterTypeVariant::Float | EvalParameterTypeVariant::String | EvalParameterTypeVariant::Bool
            if !strict =>
        {
            if eval_method_parameter_type_accepts_exact(declared, value, context, values)? {
                return Ok(None);
            }
            eval_method_parameter_scalar_coercion(variant, value, context, values)
        }
        _ => Ok(None),
    }
}

/// Parses a PHP numeric string (surrounding whitespace allowed) as a float, or `None` for a
/// leading-numeric or non-numeric one, which a `float` parameter refuses.
pub(in crate::interpreter) fn numeric_text_float(bytes: &[u8]) -> Option<f64> {
    let text = std::str::from_utf8(bytes).ok()?;
    // PHP numeric strings also accept vertical tab, unlike Rust's ASCII whitespace set.
    let numeric = text.trim_matches(|c| matches!(c, ' ' | '\t' | '\n' | '\r' | '\u{b}' | '\u{c}'));
    // Rust also parses `inf` and `nan`, which PHP does not count as numeric.
    let spelled = !numeric.is_empty()
        && numeric.bytes().any(|byte| byte.is_ascii_digit())
        && numeric.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'+' | b'-' | b'.' | b'e' | b'E'));
    if !spelled {
        return None;
    }
    numeric.parse::<f64>().ok()
}

/// Converts one owned local value, retiring the replaced cell and any unpublished result on error.
pub(in crate::interpreter) fn coerce_owned_declared_scalar_local(
    declared: &EvalParameterType,
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    with_eval_cell_replacement(value, context, values, |source, context, values| {
        let converted = coerce_declared_scalar_local(declared, source, context, values)?;
        Ok(Some(converted.unwrap_or(source)))
    })?.ok_or(EvalStatus::RuntimeFatal)
}

/// Applies the local's scalar contracts in order, transferring the owner through each conversion.
pub(in crate::interpreter) fn coerce_owned_declared_scalar_local_contracts(
    scope: &ElephcEvalScope,
    name: &str,
    mut value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    for declared in generic_local_contracts(scope, name, context) {
        value = coerce_owned_declared_scalar_local(&declared, value, context, values)?;
    }
    Ok(value)
}

/// Checks an initialized or reassigned typed local without coercing its stored value.
pub(in crate::interpreter) fn validate_generic_local(declared: &EvalParameterType, name: &str, value: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps) -> Result<(), EvalStatus> {
    if generic_value_accepts(&generic_type(declared), value, context, values)? { return Ok(()); }
    eval_throw_type_error(&format!("Typed local ${name} expects {}", generic_type(declared)), context, values)
}

/// Checks an array write against its key and element contracts before mutating storage.
pub(in crate::interpreter) fn validate_generic_local_element(declared: Option<&EvalParameterType>, array: RuntimeCellHandle, index: RuntimeCellHandle, value: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps) -> Result<(), EvalStatus> {
    let Some(declared) = declared else { return Ok(()); };
    let ty = generic_type(declared);
    // Validate the stored key type without replacing the runtime's diagnostic operand.
    let normalized = match values.type_tag(index)? {
        EVAL_TAG_FLOAT | EVAL_TAG_BOOL => Some(values.cast_int(index)?),
        EVAL_TAG_NULL => Some(values.string("")?),
        EVAL_TAG_STRING => eval_numeric_string_array_key(&values.string_bytes(index)?)
            .map(|index| values.int(index)).transpose()?,
        _ => None,
    };
    let accepted = match normalized {
        Some(key) => crate::runtime_hooks::owner_frames::with_consumed_runtime_cell(
            key, values,
            |values, key| array_write_accepts(&ty, array, key, value, context, values),
            RuntimeValueOps::release,
        ),
        None => array_write_accepts(&ty, array, index, value, context, values),
    }?;
    if accepted { return Ok(()); }
    eval_throw_type_error(&format!("Array write violates typed local {ty}"), context, values)
}

/// Checks non-null array arms and requires integer keys for indexed array contracts.
fn array_write_accepts(ty: &Type, array: RuntimeCellHandle, index: RuntimeCellHandle, value: RuntimeCellHandle, context: &ElephcEvalContext, values: &mut impl RuntimeValueOps) -> Result<bool, EvalStatus> {
    match ty {
        Type::Atom(name) => Ok(name == "array" || name == "mixed"),
        Type::Nullable(inner) => array_write_accepts(inner, array, index, value, context, values),
        Type::Union(types) => {
            for ty in types {
                if generic_value_accepts(ty, array, context, values)? && array_write_accepts(ty, array, index, value, context, values)? { return Ok(true); }
            }
            Ok(false)
        }
        Type::Apply(name, args) if name == "array" && !args.is_empty() => {
            let key = if args.len() == 1 { values.type_tag(index)? == EVAL_TAG_INT }
                else { generic_value_accepts(&args[0], index, context, values)? };
            Ok(key && generic_value_accepts(args.last().unwrap(), value, context, values)?)
        }
        _ => Ok(false),
    }
}
