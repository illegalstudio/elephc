//! Purpose:
//! Resolves the operand of `...` in a call to the array its arguments are read from.
//!
//! Called from:
//! - Every call-argument evaluator, just after it evaluated a spread argument.
//!
//! Key details:
//! - An array is used as it is; a `Traversable` is walked once, before the next argument.
//! - Integer keys of a `Traversable` only mean "positional", so they are renumbered.

use super::*;
use crate::interpreter::builtins::collection_builder::EvalArrayBuilder;

/// Returns the elements of a `Traversable` operand as an owned array, or `None` for an array.
///
/// Throws PHP's `TypeError` for any other operand.
pub(in crate::interpreter) fn eval_spread_traversable(
    operand: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    match values.type_tag(operand)? {
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => return Ok(None),
        EVAL_TAG_OBJECT => {}
        _ => return refuse_operand(context, values),
    }
    if eval_foreach_object_is_a(operand, "Iterator", context, values)? {
        return collect_iterator(operand, context, values).map(Some);
    }
    if !eval_foreach_object_is_a(operand, "IteratorAggregate", context, values)? {
        return refuse_operand(context, values);
    }
    let inner = eval_method_call_result(operand, "getIterator", Vec::new(), context, values)?;
    let collected = if values.type_tag(inner)? == EVAL_TAG_OBJECT {
        eval_spread_traversable(inner, context, values)
    } else {
        Err(EvalStatus::RuntimeFatal)
    };
    let released = eval_release_value(context, values, inner);
    let collected = collected?;
    released.map(|()| collected)
}

/// Throws the error PHP reports for an operand that has no elements.
fn refuse_operand<T>(context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps) -> Result<T, EvalStatus> {
    eval_throw_type_error("Only arrays and Traversables can be unpacked", context, values)
}

/// Walks an iterator, keeping string keys and numbering the other elements in order.
fn collect_iterator(
    iterator: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let started = eval_method_call_result(iterator, "rewind", Vec::new(), context, values)?;
    values.release(started)?;
    let mut elements = EvalArrayBuilder::assoc(values, 0)?;
    let mut positional = 0;
    let mut names = std::collections::HashSet::new();
    loop {
        let valid = eval_method_call_result(iterator, "valid", Vec::new(), context, elements.values())?;
        let more = elements.values().truthy(valid)?;
        elements.values().release(valid)?;
        if !more {
            return Ok(elements.finish());
        }
        elements.entry_with(|values| {
            let value = eval_method_call_result(iterator, "current", Vec::new(), context, values)?;
            let key = eval_method_call_result(iterator, "key", Vec::new(), context, values)
                .and_then(|key| argument_key(key, &mut positional, &mut names, context, values));
            match key {
                Ok(key) => Ok((key, value)),
                Err(status) => {
                    let _ = values.release(value);
                    Err(status)
                }
            }
        })?;
        let advanced = eval_method_call_result(iterator, "next", Vec::new(), context, elements.values())?;
        elements.values().release(advanced)?;
    }
}

/// Turns an iterator key into an argument key: a name, or the next position for an integer.
///
/// A name yielded twice throws PHP's `Error`, since the collecting array would keep one value.
fn argument_key(
    key: RuntimeCellHandle,
    positional: &mut i64,
    names: &mut std::collections::HashSet<Vec<u8>>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match values.type_tag(key)? {
        EVAL_TAG_STRING => {
            let name = values.string_bytes(key)?;
            if names.contains(&name) {
                values.release(key)?;
                let name = String::from_utf8_lossy(&name);
                return eval_throw_error(
                    &format!("Named parameter ${name} overwrites previous argument"),
                    context,
                    values,
                );
            }
            if is_integer_key(&name) {
                // The collecting array would turn this name into a position. PHP keeps it a
                // name, which no declared parameter can have.
                values.release(key)?;
                let name = String::from_utf8_lossy(&name);
                return eval_throw_error(&format!("Unknown named parameter ${name}"), context, values);
            }
            names.insert(name);
            Ok(key)
        }
        EVAL_TAG_INT => {
            values.release(key)?;
            // PHP stops at the first position after a name, without walking the rest.
            if !names.is_empty() {
                return eval_throw_error(
                    "Cannot use positional argument after named argument during unpacking", context, values,
                );
            }
            *positional += 1;
            values.int(*positional - 1)
        }
        _ => {
            values.release(key)?;
            eval_throw_error("Keys must be of type int|string during argument unpacking", context, values)
        }
    }
}

/// Returns whether a PHP array stores this string as an integer key.
fn is_integer_key(name: &[u8]) -> bool {
    std::str::from_utf8(name)
        .is_ok_and(|text| text.parse::<i64>().is_ok_and(|number| number.to_string() == text))
}
