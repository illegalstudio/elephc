//! Purpose:
//! Builds EvalIR array literals and computes PHP-compatible next keys for mixed array construction.
//!
//! Called from:
//! - `crate::interpreter::eval_expr()` for indexed and associative array literal nodes.
//!
//! Key details:
//! - Explicit keys are normalized through runtime string conversion to match PHP array-key rules.
//! - Unkeyed elements continue from the next PHP integer key after explicit keys.
//! - Construction owns operand leases until insertion finishes, including failure paths.

use super::builtins::collection_builder::EvalArrayBuilder;
use super::*;

/// Recognizes only normalized native-default metadata, not PHP-visible function calls.
pub(super) fn native_default_array_spread(element: &EvalArrayElement) -> Option<&EvalExpr> {
    let EvalArrayElement::Value(EvalExpr::Call { name, args }) = element else { return None; };
    if name != "\0elephc_native_default_array_spread" { return None; }
    let [arg] = args.as_slice() else { return None; };
    (arg.name().is_none() && !arg.is_spread()).then(|| arg.value())
}

/// Recognizes an `...$value` element of an eval array literal.
pub(super) fn array_spread(element: &EvalArrayElement) -> Option<&EvalExpr> {
    let EvalArrayElement::Value(EvalExpr::Call { name, args }) = element else { return None; };
    if name != "\0elephc_array_spread" { return None; }
    args.first().map(EvalCallArg::value)
}

/// Turns an unpacked Traversable into the array of its entries, renumbering integer keys.
fn spread_entries_of(
    source: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if values.type_tag(source)? != EVAL_TAG_OBJECT {
        return Ok(None);
    }
    let iterator = if statements::eval_foreach_object_is_a(source, "Iterator", context, values)? {
        values.retain(source)?
    } else if statements::eval_foreach_object_is_a(source, "IteratorAggregate", context, values)? {
        statements::eval_aggregate_iterator(source, context, values)?
    } else {
        return Ok(None);
    };
    // The iterator and the partial array are owned here, so a throwing method releases both.
    let mut entries = None;
    let walked = collect_spread_entries(iterator, &mut entries, context, values);
    let released = eval_release_value(context, values, iterator);
    match walked.and(released) {
        Ok(()) => Ok(entries),
        Err(status) => {
            if let Some(entries) = entries {
                let _ = eval_release_value(context, values, entries);
            }
            Err(status)
        }
    }
}

/// Walks one iterator into `entries`, leaving the partial array there when a method throws.
fn collect_spread_entries(
    iterator: RuntimeCellHandle, entries: &mut Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let mut array = values.assoc_new(0)?;
    *entries = Some(array);
    let mut position = 0;
    let rewound = eval_traversal_rewind(iterator, context, values)?;
    eval_release_value(context, values, rewound)?;
    loop {
        let valid = eval_method_call_result(iterator, "valid", Vec::new(), context, values)?;
        let more = values.truthy(valid);
        eval_release_value(context, values, valid)?;
        if !more? {
            return Ok(());
        }
        let value = eval_method_call_result(iterator, "current", Vec::new(), context, values)?;
        let key = match eval_method_call_result(iterator, "key", Vec::new(), context, values) {
            Ok(key) => key,
            Err(status) => {
                let _ = eval_release_value(context, values, value);
                return Err(status);
            }
        };
        // Both cells are released whether or not the entry is stored.
        let stored = store_spread_entry(&mut array, key, value, &mut position, context, values);
        *entries = Some(array);
        let key_released = eval_release_value(context, values, key);
        let value_released = eval_release_value(context, values, value);
        stored?;
        key_released?;
        value_released?;
        let advanced = eval_method_call_result(iterator, "next", Vec::new(), context, values)?;
        eval_release_value(context, values, advanced)?;
    }
}

/// Stores one unpacked iterator entry under its borrowed key and value.
///
/// String keys survive unpacking unless they spell an integer, integer keys take the next
/// index, and every other key is refused.
fn store_spread_entry(
    array: &mut RuntimeCellHandle, key: RuntimeCellHandle, value: RuntimeCellHandle,
    position: &mut i64, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let tag = values.type_tag(key)?;
    if tag != EVAL_TAG_STRING && tag != EVAL_TAG_INT {
        return eval_throw_error("Keys must be of type int|string during array unpacking", context, values);
    }
    if tag == EVAL_TAG_STRING
        && (key.is_name() || eval_numeric_string_array_key(&values.string_bytes(key)?).is_none())
    {
        *array = values.array_set(*array, key, value)?;
        return Ok(());
    }
    let index = values.int(*position)?;
    *position += 1;
    let inserted = values.array_set(*array, index, value);
    let released = values.release(index);
    *array = inserted?;
    released
}

/// Evaluates an indexed array literal into a boxed runtime Mixed array.
pub(super) fn eval_indexed_array(
    elements: &[EvalArrayElement],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut array = values.array_new(elements.len())?;
    context.clear_array_metadata(array);
    let mut operands = Vec::new();
    let result = (|| {
        for (index, element) in elements.iter().enumerate() {
            let index = values.int(index as i64)?;
            operands.push(index);
            let (value, target) = match element {
                EvalArrayElement::Value(element) => (eval_owned_expr(element, context, scope, values)?, None),
                EvalArrayElement::Reference(element) => {
                    eval_reference_array_element_value(element, context, scope, values)?
                }
                EvalArrayElement::KeyValue { .. } | EvalArrayElement::KeyReference { .. } => {
                    return Err(EvalStatus::UnsupportedConstruct);
                }
            };
            operands.push(value);
            array = values.array_set(array, index, value)?;
            if let Some(target) = target {
                bind_array_element_reference(context, array, index, target, values)?;
            }
        }
        Ok(())
    })();
    finish_array_literal(array, result, operands, context, values)
}

/// Evaluates an associative array literal into a boxed runtime Mixed hash.
pub(super) fn eval_assoc_array(
    elements: &[EvalArrayElement],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut array = values.assoc_new(elements.len())?;
    context.clear_array_metadata(array);
    let mut next_key = None;
    let mut operands = Vec::new();
    let result = (|| {
        for element in elements {
            let spread = array_spread(element);
            if let Some(source) = spread.or_else(|| native_default_array_spread(element)) {
                let mut source = eval_owned_expr(source, context, scope, values)?;
                operands.push(source);
                if !matches!(values.type_tag(source)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
                    let message = if spread.is_none() {
                        "Only arrays can be unpacked in constant expression"
                    } else if let Some(entries) = spread_entries_of(source, context, values)? {
                        operands.push(entries);
                        source = entries;
                        ""
                    } else {
                        "Only arrays and Traversables can be unpacked"
                    };
                    if !message.is_empty() {
                        return throwables::eval_throw_error(message, context, values);
                    }
                }
                let len = values.array_len(source)?;
                for position in 0..len {
                    let source_key = values.array_iter_key(source, position)?;
                    let source_key = if source_key.is_borrowed() { values.retain(source_key)? } else { source_key };
                    operands.push(source_key);
                    // A referenced element stays shared with the unpacked copy, as in PHP.
                    let value = values.array_get_for_structural_copy(source, source_key)?;
                    if !value.is_borrowed() { operands.push(value); }
                    let key = if values.type_tag(source_key)? == EVAL_TAG_STRING {
                        source_key
                    } else {
                        let key = take_next_array_key(&mut next_key, &mut operands, values)?;
                        validate_array_append_key(key, context, values)?;
                        key
                    };
                    if values.type_tag(key)? == EVAL_TAG_STRING {
                        if let Some(rebuilt) = detach_replaced_entry(array, key, context, values)? {
                            let previous = std::mem::replace(&mut array, rebuilt);
                            eval_release_value(context, values, previous)?;
                        }
                    }
                    array = values.array_set(array, key, value)?;
                }
                continue;
            }
            let (explicit_key, value, by_ref) = match element {
                EvalArrayElement::Value(value) => (None, value, false),
                EvalArrayElement::Reference(value) => (None, value, true),
                EvalArrayElement::KeyValue { key, value } => (Some(key), value, false),
                EvalArrayElement::KeyReference { key, value } => (Some(key), value, true),
            };
            let key = if let Some(key) = explicit_key {
                let key = eval_owned_expr(key, context, scope, values)?;
                operands.push(key);
                eval_report_float_key(key, values)?;
                next_key = eval_array_next_key_after_explicit_key(key, next_key, &mut operands, values)?;
                key
            } else {
                take_next_array_key(&mut next_key, &mut operands, values)?
            };
            let (value, target) = if by_ref {
                eval_reference_array_element_value(value, context, scope, values)?
            } else {
                (eval_owned_expr(value, context, scope, values)?, None)
            };
            operands.push(value);
            if explicit_key.is_none() {
                validate_array_append_key(key, context, values)?;
            } else {
                if let Some(rebuilt) = detach_replaced_entry(array, key, context, values)? {
                    let previous = std::mem::replace(&mut array, rebuilt);
                    eval_release_value(context, values, previous)?;
                }
            }
            array = values.array_set(array, key, value)?;
            if let Some(target) = target {
                bind_array_element_reference(context, array, key, target, values)?;
            }
        }
        Ok(())
    })();
    finish_array_literal(array, result, operands, context, values)
}

/// Takes an element's reference out before something else replaces that entry.
///
/// PHP replaces the entry, both for a repeated literal key and for `$a[k] = &$y`, so the
/// referenced slot must not be written through. The runtime setter writes into a reference,
/// hence the array is rebuilt with that slot emptied of it. Returns the rebuilt array, which
/// the caller owns; the input stays the caller's, on success and on failure.
pub(in crate::interpreter) fn detach_replaced_entry(
    array: RuntimeCellHandle, key: RuntimeCellHandle, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let exists = values.array_key_exists(key, array)?;
    let truthy = values.truthy(exists);
    values.release(exists)?;
    if !truthy? {
        return Ok(None);
    }
    let Some(replaced) = eval_array_reference_key(key, values)? else {
        return Ok(None);
    };
    context.remove_array_element_alias(array, &replaced);
    let stored = values.array_get_preserving_references(array, key)?;
    let reference = values.is_reference(stored);
    if !stored.is_borrowed() {
        eval_release_value(context, values, stored)?;
    }
    if !reference? {
        return Ok(None);
    }
    let len = values.array_len(array)?;
    let mut builder = EvalArrayBuilder::assoc(values, len)?;
    for position in 0..len {
        builder.entry_with(|values| {
            let entry_key = values.array_iter_key(array, position)?;
            let entry_key = if entry_key.is_borrowed() { values.retain(entry_key)? } else { entry_key };
            // The replaced slot keeps its place and takes its new value from the caller.
            let value = (|| {
                if eval_array_reference_key(entry_key, values)?.as_ref() == Some(&replaced) {
                    return values.null();
                }
                let value = values.array_get_preserving_references(array, entry_key)?;
                if value.is_borrowed() { values.retain(value) } else { Ok(value) }
            })();
            match value {
                Ok(value) => Ok((entry_key, value)),
                Err(status) => {
                    let _ = values.release(entry_key);
                    Err(status)
                }
            }
        })?;
    }
    let rebuilt = builder.finish();
    context.clear_array_metadata(rebuilt);
    context.clone_array_element_aliases(array, rebuilt, Some(&replaced));
    let cursor = context.array_cursor(array);
    context.set_array_cursor(rebuilt, cursor);
    let history = values.type_tag(array).and_then(|tag| {
        if tag == EVAL_TAG_ASSOC { values.array_copy_index_history(array, rebuilt) } else { Ok(()) }
    });
    if let Err(status) = history {
        let _ = values.release(rebuilt);
        return Err(status);
    }
    Ok(Some(rebuilt))
}

/// Advances the shared next-index state for ordinary entries and unpacked integer keys.
fn take_next_array_key(
    next_key: &mut Option<RuntimeCellHandle>, operands: &mut Vec<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let key = if let Some(key) = *next_key { key } else {
        let key = values.int(0)?;
        operands.push(key);
        key
    };
    let one = values.int(1)?;
    operands.push(one);
    let next = values.add(key, one)?;
    operands.push(next);
    *next_key = Some(next);
    Ok(key)
}

/// Raises PHP's catchable append overflow after the element's source evaluation.
fn validate_array_append_key(
    key: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if values.type_tag(key)? != EVAL_TAG_INT {
        return throwables::eval_throw_error(
            "Cannot add element to the array as the next element is already occupied", context, values,
        );
    }
    Ok(())
}

/// Releases construction leases and abandons the partial array on evaluation or insertion failure.
fn finish_array_literal(
    array: RuntimeCellHandle,
    result: Result<(), EvalStatus>,
    operands: Vec<RuntimeCellHandle>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut result = result;
    for operand in operands {
        let released = eval_release_value(context, values, operand);
        if result.is_ok() { result = released; }
    }
    if let Err(status) = result {
        let _ = eval_release_value(context, values, array);
        return Err(status);
    }
    Ok(array)
}

/// Acquires a by-reference array element lease and captures its writable source target.
fn eval_reference_array_element_value(
    value: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, Option<EvalReferenceTarget>), EvalStatus> {
    if let EvalExpr::LoadVar(local) = value {
        if let Some(reference) = eval_persistent_variable_reference(local, context, scope, values)? {
            return Ok((values.retain(reference)?, Some(EvalReferenceTarget::Cell { cell: reference })));
        }
    } else if values.supports_persistent_references() {
        // The property or element joins the new one in a shared cell, which keeps its type.
        match eval_reference_of(value, context, scope, values) {
            Ok(cell) => return Ok((cell, Some(EvalReferenceTarget::Cell { cell: cell.borrowed() }))),
            Err(EvalStatus::UnsupportedConstruct) => {}
            Err(status) => return Err(status),
        }
    }
    let (value, target) = eval_call_arg_value(value, context, scope, values)?;
    let Some(target) = target else {
        release_expr_result(value, context, values)?;
        return Err(EvalStatus::RuntimeFatal);
    };
    let value = if value.is_borrowed() { values.retain(value)? } else { value };
    let target = match persistent_reference_target(target)
        .and_then(|target| snapshot_persistent_array_keys(target, context, values))
    {
        Ok(target) => target,
        Err(status) => { let _ = release_expr_result(value, context, values); return Err(status); }
    };
    Ok((value, Some(target)))
}

/// Records one by-reference array element on the eval context side table.
fn bind_array_element_reference(
    context: &mut ElephcEvalContext,
    array: RuntimeCellHandle,
    key: RuntimeCellHandle,
    target: EvalReferenceTarget,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let key = eval_array_reference_key(key, values)?.ok_or(EvalStatus::RuntimeFatal)?;
    context.bind_array_element_alias(array, key, target);
    Ok(())
}

/// Reports PHP's deprecation when a fractional float is about to be used as an array key.
///
/// Call it once per PHP access, where the key is evaluated: the runtime truncates the float
/// itself, silently.
pub(in crate::interpreter) fn eval_report_float_key(
    key: RuntimeCellHandle, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if values.type_tag(key)? == EVAL_TAG_FLOAT {
        eval_int_value(key, values)?;
    }
    Ok(())
}

/// Reports whether a write's key is a hidden local, which an earlier read of the same element
/// already reported.
pub(in crate::interpreter) fn eval_key_already_read(index: &EvalExpr) -> bool {
    match index {
        EvalExpr::AtLine { value, .. } => eval_key_already_read(value),
        EvalExpr::LoadVar(name) => name.starts_with("\0w"),
        _ => false,
    }
}

/// Normalizes a PHP array key for eval reference metadata lookups.
pub(in crate::interpreter) fn eval_array_reference_key(
    key: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<EvalArrayReferenceKey>, EvalStatus> {
    Ok(Some(match values.type_tag(key)? {
        EVAL_TAG_INT => EvalArrayReferenceKey::Int(eval_int_value(key, values)?),
        EVAL_TAG_STRING => {
            let bytes = values.string_bytes(key)?;
            if let Some(key) = eval_numeric_string_array_key(&bytes).filter(|_| !key.is_name()) {
                EvalArrayReferenceKey::Int(key)
            } else {
                EvalArrayReferenceKey::String(bytes)
            }
        }
        EVAL_TAG_NULL => EvalArrayReferenceKey::String(Vec::new()),
        EVAL_TAG_BOOL | EVAL_TAG_FLOAT | EVAL_TAG_RESOURCE => {
            // The array access itself reports a fractional float key.
            EvalArrayReferenceKey::Int(eval_quiet_int_value(key, values)?)
        }
        _ => return Ok(None),
    }))
}

/// Advances an array literal's automatic key after an integer-normalized explicit key.
fn eval_array_next_key_after_explicit_key(
    key: RuntimeCellHandle,
    current_next_key: Option<RuntimeCellHandle>,
    operands: &mut Vec<RuntimeCellHandle>,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let key = match values.type_tag(key)? {
        EVAL_TAG_INT => key,
        EVAL_TAG_STRING => {
            let bytes = values.string_bytes(key)?;
            let Some(key) = eval_numeric_string_array_key(&bytes).filter(|_| !key.is_name()) else {
                return Ok(current_next_key);
            };
            let key = values.int(key)?;
            operands.push(key);
            key
        }
        EVAL_TAG_NULL => return Ok(current_next_key),
        _ => {
            let key = values.cast_int(key)?;
            operands.push(key);
            key
        }
    };
    let one = values.int(1)?;
    operands.push(one);
    let candidate = values.add(key, one)?;
    operands.push(candidate);
    let replace = if let Some(current_next_key) = current_next_key {
        let is_greater = values.compare(EvalBinOp::Gt, candidate, current_next_key)?;
        operands.push(is_greater);
        values.truthy(is_greater)?
    } else {
        true
    };
    Ok(if replace {
        Some(candidate)
    } else {
        current_next_key
    })
}

/// Parses PHP integer-string array keys that normalize to integer keys.
pub(crate) fn eval_numeric_string_array_key(bytes: &[u8]) -> Option<i64> {
    if bytes.is_empty() {
        return None;
    }

    let (negative, digits) = if bytes[0] == b'-' {
        if bytes.len() == 1 {
            return None;
        }
        (true, &bytes[1..])
    } else {
        (false, bytes)
    };

    if digits[0] == b'0' {
        return if !negative && digits.len() == 1 {
            Some(0)
        } else {
            None
        };
    }
    if digits.iter().any(|byte| !byte.is_ascii_digit()) {
        return None;
    }

    let limit = if negative {
        i64::MAX as u128 + 1
    } else {
        i64::MAX as u128
    };
    let mut value = 0u128;
    for digit in digits {
        value = (value * 10) + u128::from(digit - b'0');
        if value > limit {
            return None;
        }
    }

    if negative {
        if value == i64::MAX as u128 + 1 {
            Some(i64::MIN)
        } else {
            Some(-(value as i64))
        }
    } else {
        Some(value as i64)
    }
}
