//! Purpose:
//! Promotes live eval variables and captures into runtime-owned PHP reference cells.
//!
//! Called from:
//! - Array literal reference binding and closure capture materialization.
//!
//! Key details:
//! - Local alias groups retain one scope owner, while arrays and closures retain their own owners.
//! - Live scope targets are resolved before a persistent binding escapes its creating activation.

use super::*;

/// Obtains stable reference storage for a local or captured variable while its scope is live.
pub(in crate::interpreter) fn eval_persistent_variable_reference(
    local: &str,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    if !values.supports_persistent_references() { return Ok(None); }
    let target = scope.reference_target(local).cloned().unwrap_or_else(|| EvalReferenceTarget::Variable {
        scope: scope as *mut ElephcEvalScope, name: local.to_string(),
    });
    let reference = match persistent_reference_target(target)? {
        EvalReferenceTarget::Variable { scope: target_scope, name } => {
            promote_array_reference_variable(target_scope, &name, context, values)?
        },
        EvalReferenceTarget::Cell { cell } if values.is_reference(cell)? => cell,
        target if reference_target_has_object_root(&target) => {
            let Some(cell) = scope.visible_cell(local) else { return Ok(None); };
            if !values.is_reference(cell)? { return Ok(None); }
            cell
        },
        _ => return Ok(None),
    };
    if scope.visible_cell(local) != Some(reference) {
        for old in scope.set_respecting_references(local.to_string(), reference, ScopeCellOwnership::Borrowed) {
            values.release(old)?;
        }
    }
    Ok(Some(reference))
}
/// Gives every reference the fragment bound between native variables an independently owned
/// reference cell, which generated code adopts on reload so the binding outlives `eval()`.
#[cfg_attr(test, allow(dead_code))]
pub(crate) fn publish_native_references(
    scope: *mut ElephcEvalScope,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let (names, aliases) = {
        let source = unsafe { scope.as_ref() }.ok_or(EvalStatus::RuntimeFatal)?;
        (source.native_reference_names(), source.native_global_aliases())
    };
    for (name, target) in aliases {
        // The name takes the global's own reference cell, which the reload hands native code.
        let Some(global_scope) = context.global_scope_ptr().filter(|global| *global != scope) else {
            continue;
        };
        let reference = promote_array_reference_variable(global_scope, &target, context, values)?;
        let owned = values.retain(reference)?;
        let source = unsafe { scope.as_mut() }.ok_or(EvalStatus::RuntimeFatal)?;
        source.clear_global_alias(&name);
        source.detach_native_name(&name);
        for old in source.set_respecting_references(name, owned, ScopeCellOwnership::Owned) {
            values.release(old)?;
        }
    }
    for name in names {
        promote_array_reference_variable(scope, &name, context, values)?;
    }
    Ok(())
}

/// Promotes a live variable and its local alias group into one independently owned reference cell.
fn promote_array_reference_variable(
    scope: *mut ElephcEvalScope,
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let source = unsafe { scope.as_mut() }.ok_or(EvalStatus::RuntimeFatal)?;
    if let Some(global_name) = source.global_alias_target(name).map(str::to_string) {
        let global_scope = context.global_scope_ptr().ok_or(EvalStatus::RuntimeFatal)?;
        if global_scope != scope || global_name != name {
            return promote_array_reference_variable(global_scope, &global_name, context, values);
        }
    } else if let Some(global_scope) =
        eval_superglobal_global_scope(context, name).filter(|global| *global != scope)
    {
        // A superglobal lives in the global scope whatever scope names it.
        return promote_array_reference_variable(global_scope, name, context, values);
    }
    let (value, ownership) = source.entry(name).filter(|entry| entry.flags().is_visible())
        .map(|entry| (entry.cell(), entry.flags().ownership))
        .map_or_else(|| values.null().map(|value| (value, ScopeCellOwnership::Owned)), Ok)?;
    let types = generic_local_contracts(source, name, context);
    // A compiled reference to a typed property keeps that type under the shared reference too.
    let property = source.native_property_contract(name).filter(|binding| binding.cell != 0);
    if values.is_reference(value)? {
        context.bind_local_reference_types(value, &types);
        if let Some(property) = property { context.bind_reference_property(value, property); }
        return Ok(value);
    }
    let reference = values.reference_new(value)?;
    if let Some(property) = property { context.bind_reference_property(reference, property); }
    context.copy_array_metadata(value, reference);
    context.bind_local_reference_types(reference, &types);
    for old in source.set_reference(name.to_string(), name.to_string(), value, ownership) {
        values.release(old)?;
    }
    for old in source.set_respecting_references(name.to_string(), reference, ScopeCellOwnership::Owned) {
        values.release(old)?;
    }
    Ok(reference)
}

/// Follows captured reference targets before an array can outlive the current closure activation.
pub(in crate::interpreter) fn persistent_reference_target(mut target: EvalReferenceTarget) -> Result<EvalReferenceTarget, EvalStatus> {
    let mut seen = std::collections::HashSet::new();
    loop {
        match target {
            EvalReferenceTarget::Variable { scope, ref name } => {
                if !seen.insert((scope as usize, name.clone())) { return Err(EvalStatus::RuntimeFatal); }
                let source = unsafe { scope.as_ref() }.ok_or(EvalStatus::RuntimeFatal)?;
                let Some(parent) = source.reference_target(name).cloned() else { return Ok(target); };
                target = parent;
            },
            EvalReferenceTarget::ArrayElement { scope, array_name, index } => {
                let array_target = persistent_reference_target(EvalReferenceTarget::Variable { scope, name: array_name })?;
                return Ok(EvalReferenceTarget::NestedArrayElement { array_target: Box::new(array_target), index });
            },
            EvalReferenceTarget::NestedArrayElement { array_target, index } => {
                let array_target = persistent_reference_target(*array_target)?;
                return Ok(EvalReferenceTarget::NestedArrayElement { array_target: Box::new(array_target), index });
            },
            _ => return Ok(target),
        }
    }
}

/// Replaces native index cells of an escaping element target with Rust-owned normalized keys.
///
/// The key is read while its cell is live (a borrowed index may be a variable that is rebound
/// later), then an owned index cell is retired so the alias map never holds a native lease.
pub(in crate::interpreter) fn snapshot_persistent_array_keys(
    target: EvalReferenceTarget, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<EvalReferenceTarget, EvalStatus> {
    match target {
        EvalReferenceTarget::NestedArrayElement { array_target, index } => {
            let key = eval_array_reference_key(index, values)?.ok_or(EvalStatus::RuntimeFatal)?;
            if !index.is_borrowed() { eval_release_value(context, values, index)?; }
            let array_target = snapshot_persistent_array_keys(*array_target, context, values)?;
            Ok(EvalReferenceTarget::PersistentArrayElement { array_target: Box::new(array_target), key })
        },
        EvalReferenceTarget::PersistentArrayElement { array_target, key } => {
            let array_target = snapshot_persistent_array_keys(*array_target, context, values)?;
            Ok(EvalReferenceTarget::PersistentArrayElement { array_target: Box::new(array_target), key })
        },
        target => Ok(target),
    }
}

/// Detaches an element-alias target a stored parameter inherited from its call site.
///
/// The caller's index cells are retired once the call returns, but a promoted or static
/// by-reference alias outlives it, so the key is copied into Rust-owned data while the cell is live.
pub(in crate::interpreter) fn detach_inherited_element_target(
    target: &EvalReferenceTarget, context: &mut ElephcEvalContext, values: &mut impl RuntimeValueOps,
) -> Result<Option<EvalReferenceTarget>, EvalStatus> {
    let resolved = persistent_reference_target(target.clone())?;
    match resolved {
        EvalReferenceTarget::NestedArrayElement { .. } | EvalReferenceTarget::PersistentArrayElement { .. } => {
            snapshot_persistent_array_keys(resolved, context, values).map(Some)
        },
        _ => Ok(None),
    }
}

/// Materializes one short-lived key cell for an operation on persistent reference metadata.
pub(in crate::interpreter) fn materialize_array_reference_key(
    key: &EvalArrayReferenceKey, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match key {
        EvalArrayReferenceKey::Int(value) => values.int(*value),
        EvalArrayReferenceKey::String(bytes) => values.string_bytes_value(bytes),
    }
}

/// Identifies property-backed parameters whose call-local reference cell can safely escape.
pub(in crate::interpreter) fn reference_target_has_object_root(target: &EvalReferenceTarget) -> bool {
    match target {
        EvalReferenceTarget::ObjectProperty { .. } => true,
        EvalReferenceTarget::NestedArrayElement { array_target, .. }
        | EvalReferenceTarget::PersistentArrayElement { array_target, .. } => reference_target_has_object_root(array_target),
        _ => false,
    }
}
