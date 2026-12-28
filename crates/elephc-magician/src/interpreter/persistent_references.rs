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
        target if reference_target_has_object_root(&target)
            || matches!(target, EvalReferenceTarget::StaticProperty { .. }
                | EvalReferenceTarget::ArrayElement { .. } | EvalReferenceTarget::NestedArrayElement { .. }) => {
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
    let source_view = source.local_source_view(name, context).cloned();
    let argument_source = source.local_argument_source(name, context).cloned();
    let guarded = source.local_guard_source_view(name, context).is_some();
    let (value, ownership) = source.entry(name).filter(|entry| entry.flags().is_visible())
        .map(|entry| (entry.cell(), entry.flags().ownership))
        .map_or_else(|| values.null().map(|value| (value, ScopeCellOwnership::Owned)), Ok)?;
    let types = generic_local_contracts(source, name, context);
    if values.is_reference(value)? { context.bind_local_reference_types(value, &types); return Ok(value); }
    let reference = values.reference_new(value)?;
    context.copy_array_metadata(value, reference);
    context.bind_local_reference_types(reference, &types);
    for old in source.set_reference(name.to_string(), name.to_string(), value, ownership) {
        values.release(old)?;
    }
    for old in source.set_respecting_references(name.to_string(), reference, ScopeCellOwnership::Owned) {
        values.release(old)?;
    }
    if let Some(packet) = argument_source { source.record_local_argument_source(name.to_string(), packet); }
    if let Some(view) = source_view {
        if guarded { source.record_local_guard_source_view(name.to_string(), view, context.source_view_epoch()); }
        else { source.record_local_source_view(name.to_string(), view, context.source_view_epoch()); }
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

/// Retains the normalized keys of an element target that outlives its call site.
pub(in crate::interpreter) fn snapshot_persistent_array_keys(target: EvalReferenceTarget) -> EvalReferenceTarget {
    match target {
        EvalReferenceTarget::NestedArrayElement { array_target, index: key }
        | EvalReferenceTarget::PersistentArrayElement { array_target, key } => {
            let array_target = Box::new(snapshot_persistent_array_keys(*array_target));
            EvalReferenceTarget::PersistentArrayElement { array_target, key }
        }
        target => target,
    }
}

/// Detaches an element-alias target a stored parameter inherited from its call site.
pub(in crate::interpreter) fn detach_inherited_element_target(
    target: &EvalReferenceTarget,
) -> Result<Option<EvalReferenceTarget>, EvalStatus> {
    let resolved = persistent_reference_target(target.clone())?;
    match resolved {
        EvalReferenceTarget::NestedArrayElement { .. } | EvalReferenceTarget::PersistentArrayElement { .. } => {
            Ok(Some(snapshot_persistent_array_keys(resolved)))
        }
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
