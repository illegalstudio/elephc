//! Purpose:
//! Reads array elements, string offsets and properties the way an ordinary PHP expression does:
//! with the warnings and `TypeError`s that a probe or a write preparation does not raise.
//!
//! Called from:
//! - `super` for `$a[$k]`, `$o->p` and their dynamic and nullsafe forms, and the compound
//!   assignments that first read their target.
//!
//! Key details:
//! - Probes (`isset`, `empty`, `??`) use the silent readers of `super::evaluation` and
//!   `statements::instance_property_access`.
//! - A property is reported missing only when nothing could have answered for it: no
//!   declaration, no dynamic property and no `__get()`.

use super::*;

/// Reads a dimension as an ordinary PHP expression does: a missing key, an offset outside a
/// string and a dimension of `null` or a number answer after PHP's warning.
///
/// Probes (`isset`, `empty`, `??`) and reads that only prepare a write use
/// [`eval_array_get_result`], which stays silent.
pub(in crate::interpreter) fn eval_array_read_result(
    array: RuntimeCellHandle,
    index: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let tag = values.type_tag(array)?;
    if tag == EVAL_TAG_STRING {
        return read_string_offset(array, index, context, values);
    }
    let index_tag = values.type_tag(index)?;
    if matches!(tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC)
        && matches!(index_tag, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC | EVAL_TAG_OBJECT | EVAL_TAG_CALLABLE)
    {
        return refuse_offset_type(index, "array", context, values);
    }
    let result = eval_array_get_result(array, index, context, values)?;
    if tag == EVAL_TAG_OBJECT || !values.is_null(result)? {
        return Ok(result);
    }
    let warning = match tag {
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => missing_key_warning(array, index, values)?,
        _ => Some(format!("Trying to access array offset on {}", offset_receiver_name(array, tag, values)?)),
    };
    let Some(warning) = warning else {
        return Ok(result);
    };
    if let Err(status) = values.warning(&format!("Warning: {warning}\n")) {
        // An error handler threw, so nothing receives the null that was read.
        let _ = release_expr_result(result, context, values);
        return Err(status);
    }
    Ok(result)
}

/// Reads one byte of a string: PHP casts a scalar offset with a warning, accepts a string only
/// when it starts with an integer, and refuses every other type.
fn read_string_offset(
    string: RuntimeCellHandle,
    index: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let offset = match values.type_tag(index)? {
        EVAL_TAG_INT => eval_int_value(index, values)?,
        EVAL_TAG_NULL | EVAL_TAG_BOOL | EVAL_TAG_FLOAT => {
            values.warning("Warning: String offset cast occurred\n")?;
            eval_quiet_int_value(index, values)?
        }
        EVAL_TAG_STRING => {
            let text = values.string_bytes(index)?;
            match integer_prefix(&text) {
                Some((offset, true)) => offset,
                Some((offset, false)) => {
                    let text = String::from_utf8_lossy(&text);
                    values.warning(&format!("Warning: Illegal string offset \"{text}\"\n"))?;
                    offset
                }
                None => return refuse_offset_type(index, "string", context, values),
            }
        }
        _ => return refuse_offset_type(index, "string", context, values),
    };
    let bytes = values.string_bytes(string)?;
    let position = if offset < 0 { offset.checked_add_unsigned(bytes.len() as u64) } else { Some(offset) };
    match position.and_then(|position| usize::try_from(position).ok()).and_then(|position| bytes.get(position)) {
        Some(byte) => values.string_bytes_value(&[*byte]),
        None => {
            values.warning(&format!("Warning: Uninitialized string offset {offset}\n"))?;
            values.string("")
        }
    }
}

/// Reads the integer a numeric string starts with, and whether nothing but spaces follows it.
/// A string that starts with a float, or that overflows, has none.
fn integer_prefix(text: &[u8]) -> Option<(i64, bool)> {
    let is_space = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c);
    let start = text.iter().position(|byte| !is_space(byte))?;
    let sign = usize::from(matches!(text[start], b'+' | b'-'));
    let digits = text[start + sign..].iter().take_while(|byte| byte.is_ascii_digit()).count();
    let end = start + sign + digits;
    let rest = &text[end..];
    let float = match rest {
        [b'.', ..] => true,
        [b'e' | b'E', b'+' | b'-', digit, ..] | [b'e' | b'E', digit, ..] => digit.is_ascii_digit(),
        _ => false,
    };
    if digits == 0 || float {
        return None;
    }
    let offset = std::str::from_utf8(&text[start..end]).ok()?.parse().ok()?;
    Some((offset, rest.iter().all(is_space)))
}

/// Throws PHP's `TypeError` for an offset whose type the container never accepts.
fn refuse_offset_type<T>(
    index: RuntimeCellHandle,
    container: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    let given = eval_given_type_name(index, context, values)?;
    eval_throw_type_error(&format!("Cannot access offset of type {given} on {container}"), context, values)
}

/// Returns PHP's "Undefined array key" message when the array has no such key, or `None` when
/// the key exists and holds `null`.
fn missing_key_warning(
    array: RuntimeCellHandle,
    index: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    let Some(key) = eval_array_reference_key(index, values)? else {
        return Ok(None);
    };
    // The read already reported any deprecated key conversion, so look the converted key up.
    let (cell, name) = match &key {
        EvalArrayReferenceKey::Int(key) => (values.int(*key)?, key.to_string()),
        EvalArrayReferenceKey::String(key) => {
            (values.string_bytes_value(key)?, format!("\"{}\"", String::from_utf8_lossy(key)))
        }
    };
    let found = values.array_key_exists(cell, array);
    values.release(cell)?;
    let found = found?;
    let exists = values.truthy(found);
    values.release(found)?;
    Ok((!exists?).then(|| format!("Undefined array key {name}")))
}

/// Names a value without dimensions the way PHP's offset warning does.
fn offset_receiver_name(
    value: RuntimeCellHandle,
    tag: u64,
    values: &mut impl RuntimeValueOps,
) -> Result<&'static str, EvalStatus> {
    Ok(match tag {
        EVAL_TAG_INT => "int",
        EVAL_TAG_FLOAT => "float",
        EVAL_TAG_BOOL if values.truthy(value)? => "true",
        EVAL_TAG_BOOL => "false",
        EVAL_TAG_RESOURCE => "resource",
        _ => "null",
    })
}

/// Warns after a property read that answered `null` because there was no property to read.
///
/// `result` is that answer, which stays the value of the expression.
pub(in crate::interpreter) fn eval_warn_missing_property(
    object: RuntimeCellHandle,
    property: &str,
    result: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !values.is_null(result)? {
        return Ok(result);
    }
    let tag = values.type_tag(object)?;
    let warning = match tag {
        EVAL_TAG_OBJECT => eval_undefined_property_class(object, property, context, values)?
            .map(|class| format!("Undefined property: {class}::${property}")),
        EVAL_TAG_CALLABLE => None,
        _ => {
            let given = eval_given_type_name(object, context, values)?;
            Some(format!("Attempt to read property \"{property}\" on {given}"))
        }
    };
    if let Some(warning) = warning {
        if let Err(status) = values.warning(&format!("Warning: {warning}\n")) {
            let _ = release_expr_result(result, context, values);
            return Err(status);
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only an integer, whatever follows it, addresses a byte of a string.
    #[test]
    fn string_offsets_accept_an_integer_prefix() {
        for (text, expected) in [
            ("13", Some((13, true))),
            (" 7 ", Some((7, true))),
            ("-2", Some((-2, true))),
            ("15 and then some", Some((15, false))),
            ("1e", Some((1, false))),
            ("14.5", None),
            ("1e3", None),
            ("run away", None),
            ("", None),
            ("99999999999999999999", None),
        ] {
            assert_eq!(integer_prefix(text.as_bytes()), expected, "{text:?}");
        }
    }
}
