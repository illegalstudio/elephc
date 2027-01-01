//! Purpose:
//! Materializes what compiled code displays for an object of an eval-declared class: its
//! class name, the property table `var_dump()`, `print_r()`, `(array)`, `get_object_vars()`
//! and `serialize()` walk, and the value `json_encode()` writes.
//!
//! Called from:
//! - `crate::ffi::object_view`, on behalf of the generated runtime's object printers.
//!
//! Key details:
//! - At runtime such an object is a `stdClass` carrier, so compiled metadata alone would
//!   print the wrong class and expose private properties.
//! - Property tables use PHP's mangled keys, which the runtime printers already render as
//!   `:protected` and `:private`.
//! - `__debugInfo()`, `__serialize()`, `__sleep()` and `jsonSerialize()` run here.

use super::super::super::*;
use super::object_inventory::{eval_get_mangled_object_vars, eval_object_inventory};
use crate::interpreter::builtins::collection_builder::EvalArrayBuilder;
use crate::interpreter::builtins::eval_get_object_vars_result;

/// Which representation of an eval object the compiled caller needs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum EvalObjectView {
    /// The declared class name, as a string.
    ClassName,
    /// The rows `var_dump()` prints.
    VarDump,
    /// The rows `print_r()` prints.
    PrintR,
    /// The `(array)` cast.
    Cast,
    /// `get_object_vars()` from the named class scope.
    Visible,
    /// The entries `serialize()` writes.
    Serialize,
    /// The value `json_encode()` writes in place of the object.
    Json,
    /// `var_dump()`'s whole line for an enum case.
    EnumDumpLine,
    /// `print_r()`'s whole header line.
    PrintRHeader,
    /// The whole `serialize()` record of an enum case.
    EnumRecord,
}

/// Returns the owned value of one view, or `None` when no eval class declares the object.
pub(crate) fn eval_object_view(
    object: RuntimeCellHandle,
    view: EvalObjectView,
    scope: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let identity = values.object_identity(object)?;
    let Some(class_name) = context.dynamic_object_class(identity).map(|class| class.name().to_string())
    else {
        return Ok(None);
    };
    match view {
        EvalObjectView::EnumDumpLine | EvalObjectView::EnumRecord => {
            let Some(case) = eval_enum_case_name(identity, &class_name, context, values)? else {
                return Ok(None);
            };
            let class_name = class_name.trim_start_matches('\\');
            let text = if view == EvalObjectView::EnumDumpLine {
                format!("enum({class_name}::{case})\n")
            } else {
                format!("E:{}:\"{class_name}:{case}\";", class_name.len() + case.len() + 1)
            };
            values.string(&text).map(Some)
        }
        EvalObjectView::PrintRHeader => {
            let suffix = match context.enum_decl(&class_name).map(EvalEnum::backing_type) {
                Some(Some(EvalEnumBackingType::Int)) => "Enum:int",
                Some(Some(EvalEnumBackingType::String)) => "Enum:string",
                Some(None) => "Enum",
                None => "Object",
            };
            values.string(&format!("{} {suffix}\n", class_name.trim_start_matches('\\'))).map(Some)
        }
        EvalObjectView::ClassName => values.string(class_name.trim_start_matches('\\')).map(Some),
        EvalObjectView::Cast => eval_get_mangled_object_vars(&[object], context, values).map(Some),
        EvalObjectView::Visible => eval_scoped_object_vars(object, scope, context, values).map(Some),
        EvalObjectView::VarDump | EvalObjectView::PrintR => {
            if context.class_method(&class_name, "__debugInfo").is_none() {
                let rows = view == EvalObjectView::VarDump;
                let vars = eval_object_inventory(&[object], rows, context, values)?;
                return eval_label_visibility(vars, view == EvalObjectView::VarDump, values).map(Some);
            }
            let info = eval_method_call_result(object, "__debugInfo", Vec::new(), context, values)?;
            eval_owned_array_as_assoc(info, values).map(Some)
        }
        EvalObjectView::Serialize => {
            eval_object_serialize_entries(object, &class_name, context, values).map(Some)
        }
        EvalObjectView::Json => eval_object_json_value(object, context, values).map(Some),
    }
}

/// Returns the case name of an eval enum instance, or `None` for any other object.
fn eval_enum_case_name(
    identity: u64,
    enum_name: &str,
    context: &ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    let Some(decl) = context.enum_decl(enum_name) else { return Ok(None); };
    for case in decl.cases() {
        let Some(value) = context.enum_case(enum_name, case.name()) else { continue; };
        if values.object_identity(value)? == identity {
            return Ok(Some(case.name().to_string()));
        }
    }
    Ok(None)
}

/// Rewrites mangled property keys into the text the two dumpers print between their brackets:
/// `var_dump()` adds the quotes itself, so its label closes and reopens them.
fn eval_label_visibility(
    vars: RuntimeCellHandle,
    quoted: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let labelled = eval_labelled_copy(vars, quoted, values);
    values.release(vars)?;
    labelled
}

/// Copies the property table under printable keys, leaving public names untouched.
fn eval_labelled_copy(
    vars: RuntimeCellHandle,
    quoted: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = values.array_len(vars)?;
    let mut result = EvalArrayBuilder::assoc(values, len)?;
    for position in 0..len {
        let key = result.values().array_iter_key(vars, position)?;
        let label = eval_visibility_label(key, quoted, result.values());
        let label = match label {
            Ok(Some(label)) => {
                result.values().release(key)?;
                result.values().string(&label)?
            }
            Ok(None) => key,
            Err(status) => {
                result.values().release(key)?;
                return Err(status);
            }
        };
        match result.values().array_iter_value(vars, position) {
            Ok(value) => result.entry(|_| Ok(value), |_, _| Ok(label))?,
            Err(status) => {
                result.values().release(label)?;
                return Err(status);
            }
        }
    }
    Ok(result.finish())
}

/// Returns the printed form of a mangled key, or `None` for a public one.
fn eval_visibility_label(
    key: RuntimeCellHandle,
    quoted: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<String>, EvalStatus> {
    if values.type_tag(key)? != EVAL_TAG_STRING {
        return Ok(None);
    }
    let bytes = values.string_bytes(key)?;
    let Some(mangled) = bytes.strip_prefix(&[0]) else { return Ok(None); };
    let mangled = String::from_utf8_lossy(mangled);
    let Some((owner, name)) = mangled.split_once('\0') else { return Ok(None); };
    Ok(Some(match (owner, quoted) {
        // The leading `\0\x01` tells `var_dump()`'s key writer to add no quotes of its own.
        ("*", true) => format!("\0\x01\"{name}\":protected"),
        ("*", false) => format!("{name}:protected"),
        (_, true) => format!("\0\x01\"{name}\":\"{owner}\":private"),
        (_, false) => format!("{name}:{owner}:private"),
    }))
}

/// Runs `get_object_vars()` with the compiled caller's class scope.
fn eval_scoped_object_vars(
    object: RuntimeCellHandle,
    scope: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    context.push_class_scope(scope);
    let result = eval_get_object_vars_result(&[object], context, values);
    context.pop_class_scope();
    result
}

/// Copies an owned array, or PHP null, into a fresh associative array and releases the source.
fn eval_owned_array_as_assoc(
    source: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let copy = eval_array_as_assoc(source, values);
    values.release(source)?;
    copy
}

/// Copies a borrowed array into a fresh associative array; null yields an empty one.
fn eval_array_as_assoc(
    source: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let len = match values.type_tag(source)? {
        EVAL_TAG_ARRAY | EVAL_TAG_ASSOC => values.array_len(source)?,
        EVAL_TAG_NULL => 0,
        _ => return Err(EvalStatus::RuntimeFatal),
    };
    let mut result = EvalArrayBuilder::assoc(values, len)?;
    for position in 0..len {
        let key = result.values().array_iter_key(source, position)?;
        let value = result.values().array_iter_value(source, position);
        match value {
            Ok(value) => result.entry(|_| Ok(value), |_, _| Ok(key))?,
            Err(status) => {
                result.values().release(key)?;
                return Err(status);
            }
        }
    }
    Ok(result.finish())
}

/// Builds the serialized entries, honoring `__serialize()` and then `__sleep()`.
fn eval_object_serialize_entries(
    object: RuntimeCellHandle,
    class_name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if context.class_method(class_name, "__serialize").is_some() {
        let data = eval_method_call_result(object, "__serialize", Vec::new(), context, values)?;
        if !matches!(values.type_tag(data)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
            values.release(data)?;
            let message = format!("{class_name}::__serialize() must return an array");
            return eval_throw_type_error(&message, context, values);
        }
        return eval_owned_array_as_assoc(data, values);
    }
    if context.class_method(class_name, "__sleep").is_none() {
        return eval_get_mangled_object_vars(&[object], context, values);
    }
    let names = eval_method_call_result(object, "__sleep", Vec::new(), context, values)?;
    if !matches!(values.type_tag(names)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        // PHP warns and serializes null, which the native encoder writes for a null view.
        values.release(names)?;
        values.warning(&format!(
            "Warning: serialize(): {class_name}::__sleep() should return an array only containing \
             the names of instance-variables to serialize\n"
        ))?;
        return values.null();
    }
    let entries = eval_get_mangled_object_vars(&[object], context, values);
    let selected = entries.and_then(|entries| {
        let selected = eval_select_sleep_entries(class_name, names, entries, values);
        values.release(entries)?;
        selected
    });
    values.release(names)?;
    selected
}

/// Picks the entries `__sleep()` named, in its order, keeping their mangled keys.
///
/// A name resolves as PHP does: the public or dynamic property, then the private one of the
/// object's own class, then the protected one. A private property of a parent is not reachable.
fn eval_select_sleep_entries(
    class_name: &str,
    names: RuntimeCellHandle,
    entries: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut available = Vec::new();
    for position in 0..values.array_len(entries)? {
        let key = values.array_iter_key(entries, position)?;
        let bytes = values.string_bytes(key);
        values.release(key)?;
        available.push((bytes?, position));
    }
    let count = values.array_len(names)?;
    let mut result = EvalArrayBuilder::assoc(values, count)?;
    for position in 0..count {
        let name = result.values().array_iter_value(names, position)?;
        let bytes = result.values().string_bytes(name);
        result.values().release(name)?;
        let bytes = bytes?;
        let private = [b"\0", class_name.as_bytes(), b"\0", &bytes].concat();
        let protected = [b"\0*\0".as_slice(), &bytes].concat();
        let found = [&bytes, &private, &protected]
            .into_iter()
            .find_map(|wanted| available.iter().find(|(key, _)| key == wanted));
        if let Some((_, source)) = found {
            let source = *source;
            let key = result.values().array_iter_key(entries, source)?;
            let value = result.values().array_iter_value(entries, source)?;
            result.entry(|_| Ok(value), |_, _| Ok(key))?;
        }
    }
    Ok(result.finish())
}

/// Returns `jsonSerialize()`'s value, a backed enum's scalar, or a `stdClass` holding the
/// public properties, so compiled `json_encode()` never sees the hidden ones. A unit enum
/// returns itself, which the compiled encoder reports as `JSON_ERROR_NON_BACKED_ENUM`.
fn eval_object_json_value(
    object: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    if dynamic_object_is_a(object, "JsonSerializable", false, context, values)? == Some(true) {
        let result = eval_method_call_result(object, "jsonSerialize", Vec::new(), context, values)?;
        // PHP encodes a self-returning serializer through its public properties.
        if values.type_tag(result)? != EVAL_TAG_OBJECT || values.object_identity(result)? != values.object_identity(object)? {
            return Ok(result);
        }
        values.release(result)?;
    }
    if dynamic_object_is_a(object, "BackedEnum", false, context, values)? == Some(true) {
        return eval_property_get_result(object, "value", context, values);
    }
    if dynamic_object_is_a(object, "UnitEnum", false, context, values)? == Some(true) {
        return values.retain(object);
    }
    let public = eval_scoped_object_vars(object, "", context, values)?;
    let target = values.new_object("stdClass")?;
    let copied = eval_copy_public_entries(public, target, values);
    values.release(public)?;
    match copied {
        Ok(()) => Ok(target),
        Err(status) => {
            values.release(target)?;
            Err(status)
        }
    }
}

/// Writes each public entry into the `stdClass` view.
fn eval_copy_public_entries(
    public: RuntimeCellHandle,
    target: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    for position in 0..values.array_len(public)? {
        let key = values.array_iter_key(public, position)?;
        let bytes = values.string_bytes(key);
        values.release(key)?;
        let name = String::from_utf8(bytes?).map_err(|_| EvalStatus::RuntimeFatal)?;
        let value = values.array_iter_value(public, position)?;
        let stored = values.property_set(target, &name, value);
        values.release(value)?;
        stored?;
    }
    Ok(())
}
