//! Purpose:
//! Eval registry entry and implementation for `settype`.
//!
//! Called from:
//! - `crate::interpreter::builtins::hooks`.
//!
//! Key details:
//! - Direct calls preserve the writable first argument target and write the
//!   converted value back after source-order argument evaluation.

use super::super::super::*;

eval_builtin! {
    contract: "settype",
    area: Types,
    direct: none,
    values: Settype,
}

/// Keeps direct settype operands and reference receivers owned through conversion and writeback.
pub(in crate::interpreter) fn eval_builtin_settype_call(
    args: &[EvalCallArg], context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let modes = CallArgumentModes::for_builtin("settype");
    with_eval_call_arguments_with_modes(args, &modes, context, scope, values, |args, context, _, values| {
        let (value, target, type_name) = bind_settype_arguments(args)?;
        let Some(converted) = eval_settype_cast_value(value, type_name, values)? else {
            return values.bool_value(false);
        };
        eval_settype_keep_references(value, converted, context, values)?;
        // The write consumes the converted owner on success and rejection.
        eval_write_direct_ref_target(&target, converted, context, values, Some(ScopeCellOwnership::Owned))?;
        values.bool_value(true)
    })
}

/// Keeps the properties of an array converted to an object linked to the variables its
/// elements referenced, as PHP does, by storing each element's reference cell in the property.
pub(in crate::interpreter) fn eval_settype_keep_references(
    source: RuntimeCellHandle,
    converted: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if !matches!(values.type_tag(source)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC)
        || values.type_tag(converted)? != EVAL_TAG_OBJECT
    {
        return Ok(());
    }
    for position in 0..values.array_len(source)? {
        let key = values.array_iter_key(source, position)?;
        let reference_key = eval_array_reference_key(key, values);
        let name = values.string_bytes(key);
        values.release(key)?;
        let Some(EvalReferenceTarget::Cell { cell }) = reference_key?
            .and_then(|key| context.array_element_alias(source, &key).cloned())
        else {
            continue;
        };
        if values.is_reference(cell)? {
            values.property_set_bytes(converted, &name?, cell)?;
        }
    }
    Ok(())
}

/// Binds already evaluated named or positional operands without repeating PHP side effects.
fn bind_settype_arguments(
    args: Vec<EvaluatedCallArg>,
) -> Result<(RuntimeCellHandle, EvalReferenceTarget, RuntimeCellHandle), EvalStatus> {
    let mut variable = None;
    let mut type_name = None;
    let mut positional = 0;
    for arg in args {
        let parameter = if let Some(name) = arg.name.as_deref() { name } else {
            let name = match positional { 0 => "var", 1 => "type", _ => return Err(EvalStatus::RuntimeFatal) };
            positional += 1;
            name
        };
        match parameter {
            "var" if variable.is_none() => {
                variable = Some((arg.value, arg.ref_target.ok_or(EvalStatus::RuntimeFatal)?));
            }
            "type" if type_name.is_none() => type_name = Some(arg.value),
            _ => return Err(EvalStatus::RuntimeFatal),
        }
    }
    let (value, target) = variable.ok_or(EvalStatus::RuntimeFatal)?;
    Ok((value, target, type_name.ok_or(EvalStatus::RuntimeFatal)?))
}

/// Dispatches by-value `settype()` callable calls after argument binding.
pub(in crate::interpreter) fn eval_settype_values_result(
    evaluated_args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let [value, type_name] = evaluated_args else {
        return Err(EvalStatus::RuntimeFatal);
    };
    eval_settype_value_result(*value, *type_name, values)
}

/// Applies the `settype()` target conversion, returning an owned value, or `None` for a type
/// name PHP does not know.
pub(in crate::interpreter) fn eval_settype_cast_value(
    value: RuntimeCellHandle,
    type_name: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let type_name = values.string_bytes(type_name)?;
    let type_name = String::from_utf8_lossy(&type_name).to_ascii_lowercase();
    let converted = match type_name.as_str() {
        "bool" | "boolean" => Some(values.cast_bool(value)?),
        "float" | "double" => Some(values.cast_float(value)?),
        "int" | "integer" => Some(values.cast_int(value)?),
        "string" => Some(values.cast_string(value)?),
        "array" => Some(values.cast_array(value)?),
        "object" => Some(eval_settype_object_value(value, values)?),
        "null" => Some(values.null()?),
        _ => None,
    };
    Ok(converted)
}

/// Returns `(object) $value` as an owned value.
///
/// An object is returned as it is, an array becomes the properties of a `stdClass`, `null`
/// becomes an empty one, and any other value becomes its `scalar` property.
fn eval_settype_object_value(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(value)?;
    // A compiled closure is an object to PHP, although its cell carries the callable tag.
    if matches!(tag, EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE) {
        return values.retain(value);
    }
    let object = values.new_object("stdClass")?;
    let filled = (|| {
        if tag == EVAL_TAG_ARRAY || tag == EVAL_TAG_ASSOC {
            for position in 0..values.array_len(value)? {
                let key = values.array_iter_key(value, position)?;
                let element = values.array_get(value, key);
                let name = values.string_bytes(key);
                values.release(key)?;
                let element = element?;
                let inserted = name.and_then(|name| {
                    values.property_set_bytes(object, &name, element)
                });
                let released = values.release(element);
                inserted.and(released)?;
            }
        } else if !values.is_null(value)? {
            values.property_set(object, "scalar", value)?;
        }
        Ok(())
    })();
    if let Err(status) = filled {
        let _ = values.release(object);
        return Err(status);
    }
    Ok(object)
}

/// Evaluates by-value `settype()` callable dispatch without mutating the source argument.
pub(in crate::interpreter) fn eval_settype_value_result(
    value: RuntimeCellHandle,
    type_name: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    values.warning("settype(): Argument #1 ($var) must be passed by reference, value given")?;
    if let Some(converted) = eval_settype_cast_value(value, type_name, values)? {
        values.release(converted)?;
        return values.bool_value(true);
    }
    values.bool_value(false)
}
