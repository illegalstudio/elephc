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

/// Returns PHP's name and the declared type of a typed property. Relative names stay as written
/// for PHP's messages, so checks have to run through [`in_property_scope`].
pub(in crate::interpreter) fn typed_property_contract(
    declaring_class: &str, property: &EvalClassProperty,
) -> Option<(String, EvalParameterType)> {
    let ty = property.enforced_type()?;
    let declaring = declaring_class.trim_start_matches('\\');
    Some((format!("{declaring}::${}", property.name()), ty.clone()))
}

/// Runs `check` in the scope of the class declaring the property `name` (`Class::$property`), so
/// `self`, `static` and `parent` in its type resolve as PHP does from any caller.
pub(in crate::interpreter) fn in_property_scope<T>(
    name: &str, context: &mut ElephcEvalContext,
    check: impl FnOnce(&mut ElephcEvalContext) -> T,
) -> T {
    context.push_class_scope(name.split_once("::$").map_or(name, |(class, _)| class));
    let result = check(context);
    context.pop_class_scope();
    result
}

/// Enforces every contract on the destination before a whole-value replacement.
pub(in crate::interpreter) fn validate_generic_local_contracts(scope: &ElephcEvalScope, name: &str, value: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps) -> Result<(), EvalStatus> {
    for declared in generic_local_contracts(scope, name, context) { validate_generic_local(&declared, name, value, context, values)?; }
    for (property, ty) in scope_property_sources(context, scope, name, values)? {
        if !in_property_scope(&property, context, |context| {
            eval_method_parameter_type_accepts_exact(&ty, value, context, values)
        })? {
            return throw_property_type_error(&property, true, &ty, value, context, values);
        }
    }
    Ok(())
}

/// Converts `value` for a typed property with PHP's rule, or throws its `TypeError`.
///
/// Returns `None` when the value is already of that type, otherwise a new owned cell.
/// `through_reference` picks the wording PHP uses for a write through a reference.
pub(in crate::interpreter) fn coerce_typed_property_value(
    property: &str, through_reference: bool, ty: &EvalParameterType, value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    match eval_method_parameter_value(ty, value, context, values) {
        Ok(converted) => Ok((converted != value).then_some(converted)),
        Err(EvalStatus::RuntimeFatal) => {
            throw_property_type_error(property, through_reference, ty, value, context, values)
        }
        Err(status) => Err(status),
    }
}

/// Converts `value` for a write to a property an eval class declares with a type, resolving
/// `self`, `static` and `parent` against the declaring class as PHP does.
///
/// Returns `None` when there is no type or no conversion, otherwise a new owned cell.
pub(in crate::interpreter) fn coerce_declared_property_write(
    declaring_class: &str, property: &EvalClassProperty, value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(ty) = property.enforced_type() else { return Ok(None); };
    let name = format!("{}::${}", declaring_class.trim_start_matches('\\'), property.name());
    context.push_class_scope(declaring_class);
    let converted = coerce_typed_property_value(&name, false, ty, value, context, values);
    context.pop_class_scope();
    converted
}

/// Widens an integer default of a property declared `float` without `int`, as PHP does when it
/// compiles the declaration. Takes the evaluated default and returns the cell to keep,
/// releasing an owned one it replaces.
pub(in crate::interpreter) fn widen_float_property_default(
    property: &EvalClassProperty, value: RuntimeCellHandle, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let Some(ty) = property.enforced_type() else { return Ok(value); };
    let declares = |wanted| ty.variants().iter().any(|variant| *variant == wanted);
    if !declares(EvalParameterTypeVariant::Float) || declares(EvalParameterTypeVariant::Int)
        || values.type_tag(value)? != EVAL_TAG_INT
    {
        return Ok(value);
    }
    let widened = values.cast_float(value)?;
    if !value.is_borrowed() {
        values.release(value)?;
    }
    Ok(widened)
}

/// Formats a property's type the way PHP prints it, with union members in PHP's order.
pub(super) fn property_type_label(
    ty: &EvalParameterType, context: &ElephcEvalContext,
) -> Result<String, EvalStatus> {
    if ty.variants().iter().any(|variant| matches!(variant, EvalParameterTypeVariant::Generic(_))) {
        return Ok(generic_type(ty).to_string());
    }
    let relative = ty.variants().iter().any(|variant| matches!(variant,
        EvalParameterTypeVariant::Class(name)
            if name.eq_ignore_ascii_case("self") || name.eq_ignore_ascii_case("parent")));
    if !relative {
        return eval_boundary_type_label(ty, None, None, context);
    }
    // PHP names `self` and `parent` as written instead of the class they stand for.
    let names = ty.variants().iter().map(|variant| match variant {
        EvalParameterTypeVariant::Class(name) => name.trim_start_matches('\\').to_string(),
        _ => eval_parameter_type_error_label(&EvalParameterType::new(vec![variant.clone()], false))
            .unwrap_or_else(|| generic_type(ty).to_string()),
    }).collect::<Vec<_>>();
    Ok(if names.len() == 1 {
        elephc_builtin_contract::reflection_format::named_type(&names[0], ty.allows_null())
    } else {
        elephc_builtin_contract::reflection_format::union(names, ty.allows_null())
    })
}

/// Throws PHP's `TypeError` for a value a typed property refuses.
pub(super) fn throw_property_type_error<T>(
    property: &str, through_reference: bool, ty: &EvalParameterType, value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    let given = eval_given_type_name(value, context, values)?;
    let held = if through_reference { "reference held by " } else { "" };
    let ty = property_type_label(ty, context)?;
    let message = format!("Cannot assign {given} to {held}property {property} of type {ty}");
    eval_throw_type_error(&message, context, values)
}

/// Converts `value`, stored into a local declared `declared`, with the scalar parameter rule.
///
/// Returns `None` when `declared` is not exactly one non-nullable scalar, when the value is
/// already of that type, or when the rule refuses it; otherwise returns a new owned cell
/// holding the converted value, which the caller stores in place of `value`.
pub(in crate::interpreter) fn coerce_declared_scalar_local(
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

/// Converts `value` for every scalar contract `$name` carries (`coerce_declared_scalar_local`),
/// returning the owned cell to store instead, or `None` when no contract converted it.
///
/// An owned `value` the conversion replaces is released here; a borrowed one stays with its
/// owner.
pub(in crate::interpreter) fn coerce_declared_scalar_local_contracts(
    scope: &ElephcEvalScope,
    name: &str,
    value: RuntimeCellHandle,
    owned: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let sources = scope_property_sources(context, scope, name, values)?;
    let mut current = coerce_reference_sources(&sources, value, context, values)?;
    if current.is_some() && owned {
        eval_release_value(context, values, value)?;
    }
    for declared in generic_local_contracts(scope, name, context) {
        let source = current.unwrap_or(value);
        let Some(converted) = coerce_declared_scalar_local(&declared, source, context, values)? else {
            continue;
        };
        if current.is_some() || owned {
            eval_release_value(context, values, source)?;
        }
        current = Some(converted);
    }
    Ok(current)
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
        EVAL_TAG_STRING if !index.is_name() => eval_numeric_string_array_key(&values.string_bytes(index)?)
            .map(|index| values.int(index)).transpose()?,
        _ => None,
    };
    let accepted = array_write_accepts(&ty, array, normalized.unwrap_or(index), value, context, values);
    let released = normalized.map_or(Ok(()), |key| values.release(key));
    if accepted.and_then(|accepted| released.map(|()| accepted))? { return Ok(()); }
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
