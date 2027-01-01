//! Purpose:
//! Eval registry entry and implementation for `print_r` plus shared debug-output helpers.
//!
//! Called from:
//! - `crate::interpreter::builtins::core` direct and by-value dispatch.
//! - `crate::interpreter::builtins::core::var_dump` for shared object metadata rendering.
//!
//! Key details:
//! - `print_r($value, true)` returns captured output instead of echoing it.
//! - Object metadata helpers stay here so related debug builtins can reuse one
//!   PHP-visible object traversal model without a generic implementation bucket.

use std::collections::HashSet;

use super::super::super::*;
eval_builtin! {
    contract: "print_r",
    area: Core,
    direct: Core,
    values: Core,
}


/// Property visibility rendered by `var_dump()` and `print_r()` object output.
#[derive(Clone)]
pub(in crate::interpreter) struct EvalDebugPropertyVisibility {
    pub(in crate::interpreter) kind: EvalDebugPropertyVisibilityKind,
}

/// Concrete PHP visibility shape for one object property key.
#[derive(Clone)]
pub(in crate::interpreter) enum EvalDebugPropertyVisibilityKind {
    Public,
    Protected,
    Private(String),
}

/// Object property entry collected before rendering object headers.
#[derive(Clone)]
pub(in crate::interpreter) struct EvalDebugObjectProperty {
    pub(in crate::interpreter) name: String,
    /// Original integer dynamic key, when the property hash stored one instead of a string.
    pub(in crate::interpreter) numeric_key: Option<i64>,
    pub(in crate::interpreter) visibility: EvalDebugPropertyVisibility,
    pub(in crate::interpreter) value: RuntimeCellHandle,
    pub(in crate::interpreter) is_reference: bool,
}

/// Returns the integer key PHP's dump walker would print for one object-property key.
///
/// Dynamic-property hashes may store a numeric name as text even when PHP's visible
/// property key is an integer; canonical numeric strings therefore render unquoted.
fn eval_debug_numeric_key(
    key: RuntimeCellHandle,
    key_bytes: &[u8],
    values: &mut impl RuntimeValueOps,
) -> Result<Option<i64>, EvalStatus> {
    if values.type_tag(key)? == EVAL_TAG_INT {
        return Ok(Some(values.raw_value_word(key)? as i64));
    }
    let Ok(text) = std::str::from_utf8(key_bytes) else {
        return Ok(None);
    };
    Ok(text
        .parse::<i64>()
        .ok()
        .filter(|numeric| numeric.to_string() == text))
}

/// Evaluates PHP `print_r()` over one value and an optional return flag.

pub(in crate::interpreter) fn eval_builtin_print_r(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(1..=2).contains(&args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let value = eval_expr(&args[0], context, scope, values)?;
    let return_output = match args.get(1) {
        Some(arg) => {
            let flag = eval_expr(arg, context, scope, values)?;
            values.truthy(flag)?
        }
        None => false,
    };
    eval_print_r_value_result(value, return_output, context, values)
}

/// Evaluates already materialized `print_r()` arguments.
pub(in crate::interpreter) fn eval_print_r_result(
    args: &[RuntimeCellHandle],
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if !(1..=2).contains(&args.len()) {
        return Err(EvalStatus::RuntimeFatal);
    }
    let return_output = match args.get(1) {
        Some(flag) => values.truthy(*flag)?,
        None => false,
    };
    eval_print_r_value_result(args[0], return_output, context, values)
}

/// Renders, echoes, or returns one `print_r()` output string.
fn eval_print_r_value_result(
    value: RuntimeCellHandle,
    return_output: bool,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut output = Vec::new();
    let mut arrays_seen = Vec::new();
    let mut objects_seen = Vec::new();
    eval_print_r_append_value(
        value,
        context,
        values,
        0,
        &mut arrays_seen,
        &mut objects_seen,
        &mut output,
    )?;
    let output = values.string_bytes_value(&output)?;
    if return_output {
        Ok(output)
    } else {
        let echoed = values.echo(output);
        let released = eval_release_value(context, values, output);
        echoed?;
        released?;
        values.bool_value(true)
    }
}

/// Appends one value to a `print_r()` byte buffer.
fn eval_print_r_append_value(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
    depth: usize,
    arrays_seen: &mut Vec<usize>,
    objects_seen: &mut Vec<usize>,
    output: &mut Vec<u8>,
) -> Result<(), EvalStatus> {
    match values.type_tag(value)? {
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => {
            eval_print_r_append_array(value, context, values, depth, arrays_seen, objects_seen, output)
        }
        EVAL_TAG_OBJECT => {
            eval_print_r_append_object(value, context, values, depth, arrays_seen, objects_seen, output)
        }
        _ => {
            output.extend_from_slice(&values.string_bytes(value)?);
            Ok(())
        }
    }
}

/// Appends one array in PHP `print_r()` style.
fn eval_print_r_append_array(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
    depth: usize,
    arrays_seen: &mut Vec<usize>,
    objects_seen: &mut Vec<usize>,
    output: &mut Vec<u8>,
) -> Result<(), EvalStatus> {
    let address = value.as_ptr() as usize;
    if arrays_seen.contains(&address) {
        output.extend_from_slice(b"*RECURSION*");
        return Ok(());
    }
    arrays_seen.push(address);
    output.extend_from_slice(b"Array\n");
    eval_print_r_append_indent(depth, output);
    output.extend_from_slice(b"(\n");
    let len = values.array_len(value)?;
    for position in 0..len {
        super::native_debug::with_entry(value, position, context, values, |key, element, context, values| {
            eval_print_r_append_indent(depth + 1, output);
            output.extend_from_slice(b"[");
            output.extend_from_slice(&values.string_bytes(key)?);
            output.extend_from_slice(b"] => ");
            eval_print_r_append_value(element, context, values, depth + 2, arrays_seen, objects_seen, output)?;
            output.extend_from_slice(b"\n");
            Ok(())
        })?;
    }
    eval_print_r_append_indent(depth, output);
    output.extend_from_slice(b")\n");
    arrays_seen.pop();
    Ok(())
}

/// Appends one object in PHP `print_r()` style.
fn eval_print_r_append_object(
    value: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
    depth: usize,
    arrays_seen: &mut Vec<usize>,
    objects_seen: &mut Vec<usize>,
    output: &mut Vec<u8>,
) -> Result<(), EvalStatus> {
    let identity = eval_debug_object_identity(value, values);
    let object_key = identity.unwrap_or(value.as_ptr() as usize as u64) as usize;
    if runtime_ops::simplexml_properties::is_native(values, value, "")? {
        return eval_print_r_append_native_object(value, identity, object_key, context, values, depth, arrays_seen, objects_seen, output);
    }
    if objects_seen.contains(&object_key) {
        output.extend_from_slice(b"*RECURSION*");
        return Ok(());
    }
    objects_seen.push(object_key);
    let class_name = eval_debug_object_class_name(value, identity, context, values)?;
    let properties = eval_debug_object_properties(value, identity, &class_name, context, values)?;
    output.extend_from_slice(class_name.as_bytes());
    output.extend_from_slice(b" Object\n");
    eval_print_r_append_indent(depth, output);
    output.extend_from_slice(b"(\n");
    let rendered = properties.iter().try_for_each(|property| {
        eval_print_r_append_indent(depth + 1, output);
        eval_print_r_append_object_key(property, output);
        output.extend_from_slice(b" => ");
        eval_print_r_append_value(
            property.value,
            context,
            values,
            depth + 2,
            arrays_seen,
            objects_seen,
            output,
        )?;
        output.extend_from_slice(b"\n");
        Ok(())
    });
    let released = eval_debug_release_properties(properties, context, values);
    rendered.and(released)?;
    eval_print_r_append_indent(depth, output);
    output.extend_from_slice(b")\n");
    objects_seen.pop();
    Ok(())
}

/// Renders native debug properties after an unprotected hook, matching PHP print_r.
fn eval_print_r_append_native_object(
    value: RuntimeCellHandle,
    identity: Option<u64>,
    object_key: usize,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
    depth: usize,
    arrays_seen: &mut Vec<usize>,
    objects_seen: &mut Vec<usize>,
    output: &mut Vec<u8>,
) -> Result<(), EvalStatus> {
    let class_name = eval_debug_object_class_name(value, identity, context, values)?;
    if objects_seen.contains(&object_key) || values.debug_guard_find(value)? {
        output.extend_from_slice(class_name.as_bytes());
        output.extend_from_slice(b" Object\n *RECURSION*");
        return Ok(());
    }
    super::native_debug::with_projection(value, context, values, |hash, context, values| {
        objects_seen.push(object_key);
        let result = super::native_debug::with_guard(value, context, values, |context, values| {
            output.extend_from_slice(class_name.as_bytes());
            output.extend_from_slice(b" Object\n");
            eval_print_r_append_indent(depth, output);
            output.extend_from_slice(b"(\n");
            let len = values.array_len(hash)?;
            for position in 0..len {
                super::native_debug::with_entry(hash, position, context, values, |key, element, context, values| {
                    eval_print_r_append_indent(depth + 1, output);
                    output.extend_from_slice(b"[");
                    output.extend_from_slice(&values.string_bytes(key)?);
                    output.extend_from_slice(b"] => ");
                    eval_print_r_append_value(element, context, values, depth + 2, arrays_seen, objects_seen, output)?;
                    output.extend_from_slice(b"\n");
                    Ok(())
                })?;
            }
            eval_print_r_append_indent(depth, output);
            output.extend_from_slice(b")\n");
            Ok(())
        });
        objects_seen.pop();
        result
    })
}

/// Appends one object property key for `print_r()`.
fn eval_print_r_append_object_key(property: &EvalDebugObjectProperty, output: &mut Vec<u8>) {
    output.extend_from_slice(b"[");
    output.extend_from_slice(property.name.as_bytes());
    match &property.visibility.kind {
        EvalDebugPropertyVisibilityKind::Public => {}
        EvalDebugPropertyVisibilityKind::Protected => output.extend_from_slice(b":protected"),
        EvalDebugPropertyVisibilityKind::Private(class_name) => {
            output.extend_from_slice(b":");
            output.extend_from_slice(class_name.as_bytes());
            output.extend_from_slice(b":private");
        }
    }
    output.extend_from_slice(b"]");
}

/// Appends the four-space indentation used by PHP `print_r()`.
fn eval_print_r_append_indent(depth: usize, output: &mut Vec<u8>) {
    for _ in 0..depth {
        output.extend_from_slice(b"    ");
    }
}

/// Returns an object identity without turning non-object-like values into fatals.
pub(in crate::interpreter) fn eval_debug_object_identity(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Option<u64> {
    values.object_identity(value).ok()
}

/// Resolves the PHP-visible class name for one object value.
pub(in crate::interpreter) fn eval_debug_object_class_name(
    value: RuntimeCellHandle,
    identity: Option<u64>,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    if let Some(identity) = identity {
        if let Some(class) = context.dynamic_object_class(identity) {
            return Ok(class.name().trim_start_matches('\\').to_string());
        }
    }
    let class_name = values.object_class_name(value)?;
    let bytes = values.string_bytes(class_name)?;
    values.release(class_name)?;
    String::from_utf8(trim_leading_namespace_separator(&bytes).to_vec())
        .map_err(|_| EvalStatus::RuntimeFatal)
}

/// Collects object properties visible to debug-output rendering.
pub(in crate::interpreter) fn eval_debug_object_properties(
    object: RuntimeCellHandle,
    identity: Option<u64>,
    class_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<EvalDebugObjectProperty>, EvalStatus> {
    let mut properties = Vec::new();
    match eval_debug_collect_properties(object, identity, class_name, &mut properties, context, values) {
        Ok(()) => Ok(properties),
        Err(status) => {
            let _ = eval_debug_release_properties(properties, context, values);
            Err(status)
        }
    }
}

/// Releases the property values that debug-output rows own.
pub(in crate::interpreter) fn eval_debug_release_properties(
    properties: Vec<EvalDebugObjectProperty>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    properties.into_iter().fold(Ok(()), |released, property| {
        released.and(eval_release_value(context, values, property.value))
    })
}

/// Takes ownership of one property read and reports whether its slot holds a reference that
/// something else still shares, which `var_dump()` marks with `&`.
fn eval_debug_owned_property(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(RuntimeCellHandle, bool), EvalStatus> {
    if !values.is_reference(value)? {
        return Ok((eval_debug_owned_value(value, values)?, false));
    }
    // The slot keeps the reference cell alive, so the read's own count is left out of the test.
    if !value.is_borrowed() {
        values.release(value)?;
    }
    let shared = values.reference_is_shared(value);
    let value = values.retain(value)?;
    match shared {
        Ok(shared) => Ok((value, shared)),
        Err(status) => {
            let _ = values.release(value);
            Err(status)
        }
    }
}

/// Returns `value` as a cell the caller owns, retaining a borrowed storage read.
fn eval_debug_owned_value(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if value.is_borrowed() { values.retain(value) } else { Ok(value) }
}

/// Appends the rows of one object to `properties`, which keeps what was read before a failure.
fn eval_debug_collect_properties(
    object: RuntimeCellHandle,
    identity: Option<u64>,
    class_name: &str,
    properties: &mut Vec<EvalDebugObjectProperty>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if eval_debug_info_properties(object, class_name, properties, context, values)? {
        return Ok(());
    }
    if let Some(identity) = identity {
        if context.dynamic_object_class(identity).is_some() {
            return eval_debug_dynamic_object_properties(object, identity, class_name, properties, context, values);
        }
    }
    if let Some(mangled) = eval_compiled_user_object_vars(object, context, values)? {
        let collected = eval_debug_mangled_properties(mangled, properties, values);
        let released = eval_release_value(context, values, mangled);
        return collected.and(released);
    }
    eval_debug_public_object_properties(object, properties, values)
}

/// Turns a mangled property array into debug-output rows that own their values.
fn eval_debug_mangled_properties(
    mangled: RuntimeCellHandle,
    properties: &mut Vec<EvalDebugObjectProperty>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let count = values.array_len(mangled)?;
    for position in 0..count {
        let key = values.array_iter_key(mangled, position)?;
        let read = values.string_bytes(key).and_then(|key_bytes| {
            let numeric_key = eval_debug_numeric_key(key, &key_bytes, values)?;
            let name = String::from_utf8(key_bytes).map_err(|_| EvalStatus::RuntimeFatal)?;
            let value = values.array_get(mangled, key)?;
            Ok((name, numeric_key, eval_debug_owned_value(value, values)?))
        });
        let released = values.release(key);
        let (name, numeric_key, value) = read?;
        if let Err(status) = released {
            let _ = values.release(value);
            return Err(status);
        }
        let (kind, name) = match name.strip_prefix('\0').and_then(|rest| rest.split_once('\0')) {
            Some(("*", name)) => (EvalDebugPropertyVisibilityKind::Protected, name.to_string()),
            Some((class, name)) => {
                (EvalDebugPropertyVisibilityKind::Private(class.to_string()), name.to_string())
            }
            None => (EvalDebugPropertyVisibilityKind::Public, name),
        };
        properties.push(EvalDebugObjectProperty {
            name,
            numeric_key,
            visibility: EvalDebugPropertyVisibility { kind },
            value,
            is_reference: false,
        });
    }
    Ok(())
}

/// Replaces the object's visible properties with `__debugInfo()`'s returned array, as PHP's
/// `var_dump()` and `print_r()` do. Returns `false` when the object has no such method.
fn eval_debug_info_properties(
    object: RuntimeCellHandle,
    class_name: &str,
    properties: &mut Vec<EvalDebugObjectProperty>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let declared = context.class_method(class_name, "__debugInfo").is_some()
        || context
            .native_method_signature(class_name, "__debugInfo")
            .is_some()
        || eval_aot_method_dispatch_metadata_in_hierarchy(
            class_name,
            "__debugInfo",
            context,
            values,
        )?
        .is_some();
    if !declared {
        return Ok(false);
    }
    let result = eval_method_call_result(object, "__debugInfo", Vec::new(), context, values)?;
    let tag = values.type_tag(result)?;
    if tag == EVAL_TAG_NULL {
        // PHP 8.5 deprecates `null` but keeps the empty property table it produces.
        values.release(result)?;
        return Ok(true);
    }
    if tag != EVAL_TAG_ARRAY && tag != EVAL_TAG_ASSOC {
        values.release(result)?;
        return Err(EvalStatus::RuntimeFatal);
    }
    let mut rows = Vec::new();
    let collected = eval_debug_info_rows(result, &mut rows, values);
    let released = values.release(result);
    let mut dynamic = Vec::new();
    let collected = collected.and(released).and_then(|()| {
        if !elephc_builtin_contract::lookup_class(class_name)
            .is_some_and(|class| class.dump_dynamic_properties_first)
        {
            return Ok(());
        }
        // GMP's internal debug handler prints the dynamic-property tail first and then its
        // virtual `num` row, unlike a userland `__debugInfo()` that replaces the table.
        eval_debug_append_dynamic_public_properties(
            object,
            &HashSet::new(),
            &HashSet::new(),
            &mut dynamic,
            values,
        )
    });
    // The rows go to the caller even on failure, so that it releases them.
    properties.append(&mut dynamic);
    properties.append(&mut rows);
    collected.map(|()| true)
}

/// Appends one public row per entry of the array `__debugInfo()` returned.
fn eval_debug_info_rows(
    result: RuntimeCellHandle,
    properties: &mut Vec<EvalDebugObjectProperty>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let len = values.array_len(result)?;
    for position in 0..len {
        let key = values.array_iter_key(result, position)?;
        let key_bytes = values.string_bytes(key)?;
        let numeric_key = eval_debug_numeric_key(key, &key_bytes, values)?;
        values.release(key)?;
        let name = String::from_utf8(key_bytes).map_err(|_| EvalStatus::RuntimeFatal)?;
        let value = values.array_iter_value(result, position)?;
        let value = eval_debug_owned_value(value, values)?;
        properties.push(EvalDebugObjectProperty {
            name,
            numeric_key,
            visibility: EvalDebugPropertyVisibility {
                kind: EvalDebugPropertyVisibilityKind::Public,
            },
            value,
            is_reference: false,
        });
    }
    Ok(())
}

/// Collects eval-declared object properties plus public dynamic properties.
fn eval_debug_dynamic_object_properties(
    object: RuntimeCellHandle,
    identity: u64,
    class_name: &str,
    properties: &mut Vec<EvalDebugObjectProperty>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let mut storage_keys = HashSet::new();
    let mut emitted_public_names = HashSet::new();

    for class in context.class_chain(class_name) {
        for property in class.properties() {
            if property.is_static() {
                continue;
            }
            let storage_name = eval_instance_property_storage_name(class.name(), property);
            storage_keys.insert(storage_name.clone());
            if !property.is_virtual()
                && !context.dynamic_property_is_initialized(identity, &storage_name)
            {
                continue;
            }
            let alias = context.dynamic_property_alias(identity, &storage_name).cloned();
            let value = match &alias {
                Some(target) => eval_reference_target_value(target, context, values)?,
                None => values.property_get(object, &storage_name)?,
            };
            let value = eval_debug_owned_value(value, values)?;
            if property.visibility() == EvalVisibility::Public {
                emitted_public_names.insert(property.name().to_string());
            }
            properties.push(EvalDebugObjectProperty {
                name: property.name().to_string(),
                numeric_key: None,
                visibility: eval_debug_property_visibility(class.name(), property.visibility()),
                value,
                is_reference: alias.is_some(),
            });
        }
    }

    eval_debug_append_dynamic_public_properties(
        object,
        &storage_keys,
        &emitted_public_names,
        properties,
        values,
    )
}

/// Appends dynamic public properties stored directly on an eval object.
fn eval_debug_append_dynamic_public_properties(
    object: RuntimeCellHandle,
    storage_keys: &HashSet<String>,
    emitted_public_names: &HashSet<String>,
    properties: &mut Vec<EvalDebugObjectProperty>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let property_count = values.object_property_len(object)?;
    for position in 0..property_count {
        let key = values.object_property_iter_key(object, position)?;
        let key_bytes = values.string_bytes(key)?;
        let numeric_key = eval_debug_numeric_key(key, &key_bytes, values)?;
        values.release(key)?;
        let key_name = String::from_utf8(key_bytes).map_err(|_| EvalStatus::RuntimeFatal)?;
        if key_name.contains('\0')
            || storage_keys.contains(&key_name)
            || emitted_public_names.contains(&key_name)
        {
            continue;
        }
        let value = values.property_get(object, &key_name)?;
        let (value, is_reference) = eval_debug_owned_property(value, values)?;
        properties.push(EvalDebugObjectProperty {
            name: key_name,
            numeric_key,
            visibility: EvalDebugPropertyVisibility {
                kind: EvalDebugPropertyVisibilityKind::Public,
            },
            value,
            is_reference,
        });
    }
    Ok(())
}

/// Collects public bridge-visible properties for non-eval runtime objects.
fn eval_debug_public_object_properties(
    object: RuntimeCellHandle,
    properties: &mut Vec<EvalDebugObjectProperty>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let property_count = values.object_property_len(object)?;
    for position in 0..property_count {
        let key = values.object_property_iter_key(object, position)?;
        let key_bytes = values.string_bytes(key)?;
        let numeric_key = eval_debug_numeric_key(key, &key_bytes, values)?;
        values.release(key)?;
        let key_name = String::from_utf8(key_bytes).map_err(|_| EvalStatus::RuntimeFatal)?;
        let value = values.property_get(object, &key_name)?;
        let (value, is_reference) = eval_debug_owned_property(value, values)?;
        properties.push(EvalDebugObjectProperty {
            name: key_name,
            numeric_key,
            visibility: EvalDebugPropertyVisibility {
                kind: EvalDebugPropertyVisibilityKind::Public,
            },
            value,
            is_reference,
        });
    }
    Ok(())
}

/// Converts eval visibility metadata into debug-output key metadata.
fn eval_debug_property_visibility(
    declaring_class: &str,
    visibility: EvalVisibility,
) -> EvalDebugPropertyVisibility {
    let kind = match visibility {
        EvalVisibility::Public => EvalDebugPropertyVisibilityKind::Public,
        EvalVisibility::Protected => EvalDebugPropertyVisibilityKind::Protected,
        EvalVisibility::Private => {
            EvalDebugPropertyVisibilityKind::Private(declaring_class.trim_start_matches('\\').to_string())
        }
    };
    EvalDebugPropertyVisibility { kind }
}

/// Removes a leading PHP namespace separator from a runtime class-name byte slice.
fn trim_leading_namespace_separator(bytes: &[u8]) -> &[u8] {
    bytes.strip_prefix(b"\\").unwrap_or(bytes)
}
