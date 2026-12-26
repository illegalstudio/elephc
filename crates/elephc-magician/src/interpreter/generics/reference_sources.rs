//! Purpose:
//! Enforces the types of every property that holds one shared reference.
//!
//! Called from:
//! - Writes through a variable or reference cell, and `$object->name = &$value` bindings.
//! - Compiled writes to a variable eval() bound, through `crate::ffi::reference_constraints`.
//!
//! Key details:
//! - Follows php-src's `zend_verify_ref_assignable_zval`: each holder is checked in binding
//!   order, and every holder must convert the value to the same result.
//! - A property that was unset, rebound or destroyed no longer counts.

use super::*;

/// Returns the typed properties currently holding the reference `wrapper`, oldest binding first.
pub(in crate::interpreter) fn live_reference_sources(
    context: &ElephcEvalContext, wrapper: RuntimeCellHandle, values: &mut impl RuntimeValueOps,
) -> Result<Vec<(String, EvalParameterType)>, EvalStatus> {
    let mut sources = Vec::new();
    for binding in crate::context::reference_properties(wrapper) {
        if binding.cell == 0 || values.reference_cell_constrains(binding.cell, Some(wrapper))? {
            sources.push((binding.order, binding.property, binding.ty));
        }
    }
    declared_reference_sources(context, wrapper, &mut sources);
    sources.sort_by_key(|(order, _, _)| *order);
    Ok(sources.into_iter().map(|(_, property, ty)| (property, ty)).collect())
}

/// What a compiled write through a reference eval() created has to respect.
#[cfg_attr(test, allow(dead_code))]
pub(crate) enum CompiledWriteConstraint {
    /// No typed property eval knows holds the reference.
    None,
    /// One compiled property holds it: the address of the cell that carries its type.
    PropertyCell(usize),
    /// Only eval can check the holders: several of them, or a property of an evaluated class.
    Evaluated(*mut ElephcEvalContext),
}

/// Finds which typed properties a compiled write through the reference `wrapper` must satisfy.
///
/// A lone compiled static property is left to the caller, which checks it by its address.
///
/// # Safety
/// Every context registered on this thread must be live.
#[cfg_attr(test, allow(dead_code))]
pub(crate) unsafe fn compiled_write_constraint(
    wrapper: RuntimeCellHandle, values: &mut impl RuntimeValueOps,
) -> Result<CompiledWriteConstraint, EvalStatus> {
    let mut cells = Vec::new();
    for binding in crate::context::reference_properties(wrapper) {
        if binding.cell != 0 && values.reference_cell_constrains(binding.cell, Some(wrapper))? {
            cells.push(binding.cell);
        }
    }
    let mut evaluated = None;
    let mut most = 0;
    for context in crate::context::live_native_contexts() {
        let Some(owner) = (unsafe { context.as_ref() }) else { continue; };
        if !owner.has_abi_owners() || owner.teardown_active() { continue; }
        let count = live_reference_sources(owner, wrapper, values)?.len();
        let compiled_static = cells.is_empty() && count == 1
            && owner.static_properties_referencing(wrapper).iter()
                .any(|(_, _, (class, name))| owner.class_property(class, name).is_none());
        // A lone compiled property is checked natively, by the cell that carries its type.
        let native = count == cells.len() && count <= 1 || compiled_static;
        if count > most && !native {
            most = count;
            evaluated = Some(context);
        }
    }
    Ok(match (evaluated, cells.first()) {
        (Some(context), _) => CompiledWriteConstraint::Evaluated(context),
        (None, Some(cell)) => CompiledWriteConstraint::PropertyCell(*cell),
        (None, None) => CompiledWriteConstraint::None,
    })
}

/// Converts a value compiled code writes through `wrapper`, in the writing file's typing mode.
///
/// Returns an owned cell; a refused value schedules PHP's `TypeError` in the context.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn coerce_compiled_reference_write(
    wrapper: RuntimeCellHandle, value: RuntimeCellHandle, strict_types: bool,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let sources = live_reference_sources(context, wrapper, values)?;
    let caller_mode = context.strict_types();
    context.set_strict_types(strict_types);
    let converted = coerce_reference_sources(&sources, value, context, values);
    context.set_strict_types(caller_mode);
    match converted? {
        Some(converted) => Ok(converted),
        None => values.retain(value),
    }
}

/// Returns the typed properties constraining a local: a compiled alias by name, then every
/// property that holds the local's reference cell.
pub(in crate::interpreter) fn scope_property_sources(
    context: &ElephcEvalContext, scope: &ElephcEvalScope, name: &str, values: &mut impl RuntimeValueOps,
) -> Result<Vec<(String, EvalParameterType)>, EvalStatus> {
    let mut sources = Vec::new();
    if let Some(binding) = scope.native_property_contract(name) {
        if binding.cell == 0 || values.reference_cell_constrains(binding.cell, None)? {
            sources.push((binding.property, binding.ty));
        }
    }
    if let Some(wrapper) = visible_scope_cell(context, scope, name) {
        for source in live_reference_sources(context, wrapper, values)? {
            if !sources.iter().any(|(property, _)| *property == source.0) {
                sources.push(source);
            }
        }
    }
    Ok(sources)
}

/// Adds the typed properties of eval classes whose slot holds the reference `wrapper`.
///
/// Unsetting or rebinding the property, or destroying its object, drops the slot's alias, so the
/// declared type stops applying by itself.
fn declared_reference_sources(
    context: &ElephcEvalContext, wrapper: RuntimeCellHandle,
    sources: &mut Vec<(u64, String, EvalParameterType)>,
) {
    for (order, (identity, storage)) in context.dynamic_properties_referencing(wrapper) {
        let Some(class) = context.dynamic_object_class(identity) else { continue };
        for declaring in context.class_chain(class.name()) {
            for property in declaring.properties().iter().filter(|property| !property.is_static()) {
                if eval_instance_property_storage_name(declaring.name(), property) == storage {
                    if let Some((name, ty)) = typed_property_contract(declaring.name(), property) {
                        sources.push((order, name, ty));
                    }
                }
            }
        }
    }
    for (order, written, (class, name)) in context.static_properties_referencing(wrapper) {
        if let Some((declaring, property)) = context.class_property(&class, &name) {
            if let Some((name, ty)) = typed_property_contract(&declaring, &property) {
                sources.push((order, name, ty));
            }
        } else if let Some(ty) = context.native_property_type(&class, &name) {
            sources.push((order, format!("{written}::${name}"), ty));
        }
    }
}

/// Converts a value written through a reference for every property holding it.
///
/// Returns `None` when the value is stored as is, otherwise a new owned cell. Throws PHP's
/// `TypeError` when a holder refuses the value, or when two holders would not store the same one.
pub(in crate::interpreter) fn coerce_reference_sources(
    sources: &[(String, EvalParameterType)], value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(((first_name, first_ty), rest)) = sources.split_first() else { return Ok(None); };
    let converted = in_property_scope(first_name, context, |context| {
        coerce_typed_property_value(first_name, true, first_ty, value, context, values)
    });
    let converted = chain_as_type_error(converted, first_name, first_ty, value, context, values)?;
    for (name, ty) in rest {
        let holder = in_property_scope(name, context, |context| require_same_conversion(
            (first_name, first_ty), (name, ty), value, converted, context, values,
        ));
        if let Err(status) = holder {
            release_converted(converted, context, values)?;
            return Err(status);
        }
    }
    Ok(converted)
}

/// Throws PHP's `TypeError` unless a later holder of a reference stores `value` as the first one
/// does. `converted` stays owned by the caller.
fn require_same_conversion(
    (first_name, first_ty): (&str, &EvalParameterType), (name, ty): (&str, &EvalParameterType),
    value: RuntimeCellHandle, converted: Option<RuntimeCellHandle>,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if eval_method_parameter_type_accepts_exact(ty, value, context, values)? {
        if converted.is_none() {
            return Ok(());
        }
    } else {
        let tag = values.type_tag(value)?;
        // PHP names the refusing property alone when no conversion could ever apply.
        if matches!(tag, EVAL_TAG_NULL | EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) || !has_scalar_member(ty) {
            return throw_property_type_error(name, true, ty, value, context, values);
        }
        if let Some(expected) = converted {
            let same = same_converted_value(ty, value, expected, context, values);
            if chain_as_type_error(same, name, ty, value, context, values)? {
                return Ok(());
            }
        }
    }
    let given = eval_given_type_name(value, context, values)?;
    let message = format!(
        "Cannot assign {given} to reference held by property {first_name} of type {} and property {name} of type {}, as this would result in an inconsistent type conversion",
        property_type_label(first_ty, context)?, property_type_label(ty, context)?,
    );
    eval_throw_type_error(&message, context, values)
}

/// PHP still reports a conversion that user code interrupted, such as an error handler throwing
/// on a deprecation, as a refused reference write, with that exception as its previous one.
fn chain_as_type_error<T>(
    result: Result<T, EvalStatus>, name: &str, ty: &EvalParameterType, value: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    if !matches!(result, Err(EvalStatus::UncaughtThrowable)) {
        return result;
    }
    let previous = context.take_pending_throw().ok_or(EvalStatus::RuntimeFatal)?;
    let class = values.object_class_name(previous)?;
    let is_type_error = values.string_bytes(class)? == b"TypeError";
    values.release(class)?;
    if is_type_error {
        // The refusal itself.
        context.set_pending_throw(previous);
        return Err(EvalStatus::UncaughtThrowable);
    }
    let message = eval_given_type_name(value, context, values).and_then(|given| Ok(format!(
        "Cannot assign {given} to reference held by property {name} of type {}",
        property_type_label(ty, context)?,
    )));
    // The new TypeError takes its own reference to the interrupting exception.
    let thrown = message.and_then(|message| eval_throw_builtin_exception_with_previous(
        "TypeError", &message, Some(previous), context, values,
    ));
    let released = eval_release_value(context, values, previous);
    released.and(thrown)
}

/// Returns whether PHP could ever convert a scalar to a member of `ty`.
fn has_scalar_member(ty: &EvalParameterType) -> bool {
    ty.variants().iter().any(|variant| matches!(variant,
        EvalParameterTypeVariant::Int | EvalParameterTypeVariant::Float
            | EvalParameterTypeVariant::String | EvalParameterTypeVariant::Bool))
}

/// Returns whether `ty` converts `value` to exactly `expected`.
fn same_converted_value(
    ty: &EvalParameterType, value: RuntimeCellHandle, expected: RuntimeCellHandle,
    context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    let converted = match eval_method_parameter_value(ty, value, context, values) {
        Ok(converted) => converted,
        Err(EvalStatus::RuntimeFatal) => return Ok(false),
        Err(status) => return Err(status),
    };
    let identical = values.compare(EvalBinOp::StrictEq, converted, expected)?;
    let same = values.truthy(identical);
    values.release(identical)?;
    if converted != value {
        eval_release_value(context, values, converted)?;
    }
    same
}

/// Releases the converted cell of a write that is about to throw.
fn release_converted(
    converted: Option<RuntimeCellHandle>, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    match converted {
        Some(converted) => eval_release_value(context, values, converted),
        None => Ok(()),
    }
}

/// Refuses binding a property of type `ty` to a reference other typed properties hold, unless
/// the reference's value already has that type.
pub(in crate::interpreter) fn require_compatible_reference(
    sources: &[(String, EvalParameterType)], name: &str, ty: &EvalParameterType,
    value: RuntimeCellHandle, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some((first_name, first_ty)) = sources.first() else { return Ok(()); };
    if in_property_scope(name, context, |context| {
        eval_method_parameter_type_accepts_exact(ty, value, context, values)
    })? {
        return Ok(());
    }
    // A value the new property cannot convert is reported as a plain assignment to it.
    match in_property_scope(name, context, |context| eval_method_parameter_value(ty, value, context, values)) {
        Ok(converted) => {
            if converted != value {
                eval_release_value(context, values, converted)?;
            }
        }
        Err(EvalStatus::RuntimeFatal) => {
            return throw_property_type_error(name, false, ty, value, context, values);
        }
        Err(status) => return Err(status),
    }
    let given = eval_given_type_name(value, context, values)?;
    let message = format!(
        "Reference with value of type {given} held by property {first_name} of type {} is not compatible with property {name} of type {}",
        property_type_label(first_ty, context)?, property_type_label(ty, context)?,
    );
    eval_throw_type_error(&message, context, values)
}
