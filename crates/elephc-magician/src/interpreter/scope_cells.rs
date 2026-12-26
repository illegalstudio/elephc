//! Purpose:
//! Provides scope-cell read, write, unset, global-alias, and reference-alias helpers for eval execution.
//!
//! Called from:
//! - `crate::interpreter::statements` and `crate::interpreter::expressions`.
//!
//! Key details:
//! - Global aliases redirect through `ElephcEvalContext` while local aliases stay in the materialized eval scope.
//! - PHP superglobals resolve through the same global scope from every scope, as if each scope
//!   had declared them `global`, but only while an `eval()` call is executing, when the frame
//!   that installed that scope is known to be alive; otherwise they stay local.
//! - Replaced owned cells are released by callers through existing scope APIs.

use super::*;

/// PHP's superglobals: every scope sees them without a `global` statement.
pub(in crate::interpreter) const EVAL_SUPERGLOBALS: [&str; 8] =
    ["_SERVER", "_GET", "_POST", "_COOKIE", "_FILES", "_ENV", "_REQUEST", "_SESSION"];

/// Returns the global scope a superglobal named `name` resolves through, when one is reachable.
///
/// `None` for any other name, outside an executing `eval()` call (a callback can run in a
/// retained context whose global scope has already been freed), or when no global scope is
/// installed; the superglobal then resolves in the current scope.
pub(in crate::interpreter) fn eval_superglobal_global_scope(
    context: &ElephcEvalContext,
    name: &str,
) -> Option<*mut ElephcEvalScope> {
    if !EVAL_SUPERGLOBALS.contains(&name) || !context.in_eval_execution() {
        return None;
    }
    context.global_scope_ptr()
}

/// Returns the global-scope name a variable resolves through, if any.
///
/// That is the target of an explicit `global` alias, or the variable itself when it is one of
/// PHP's superglobals and a global scope is reachable.
fn eval_global_target<'a>(
    context: &ElephcEvalContext,
    scope: &'a ElephcEvalScope,
    name: &'a str,
) -> Option<&'a str> {
    scope.global_alias_target(name).or_else(|| {
        eval_superglobal_global_scope(context, name).map(|_| name)
    })
}

/// Returns the distinct global scope a superglobal write must use, or `None` to stay local.
///
/// Explicit `global` aliases keep their stricter contract (a missing global scope is fatal),
/// so they are left to the callers' alias branches.
fn eval_superglobal_scope(
    context: &ElephcEvalContext,
    scope: &ElephcEvalScope,
    name: &str,
) -> Option<*mut ElephcEvalScope> {
    if scope.global_alias_target(name).is_some() {
        return None;
    }
    eval_superglobal_global_scope(context, name)
        .filter(|global| *global != scope as *const ElephcEvalScope as *mut ElephcEvalScope)
}

/// Runs one call and holds every compiled global its arguments read until the call has finished.
///
/// Builtins evaluate later arguments, callbacks and string conversions while they still borrow
/// earlier ones. Compiled code reached that way can replace such a global, which releases its
/// cell at once, so `borrow_scope_cell` leases it here. PHP's own argument copies live as long.
/// Only argument values are leased: `without_call_leases` excludes what is read to compute them.
pub(in crate::interpreter) fn with_call_leases<V: RuntimeValueOps>(
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut V,
    call: impl FnOnce(&mut ElephcEvalContext, &mut ElephcEvalScope, &mut V)
        -> Result<RuntimeCellHandle, EvalStatus>,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let outer = scope.replace_call_leases(Some(Vec::new()));
    let result = call(context, scope, values);
    let leases = scope.replace_call_leases(outer).unwrap_or_default();
    if leases.is_empty() { return result; }
    finish_eval_argument_values(result, leases, context, values)
}

/// Evaluates something that owns what it reads, so its reads need no lease until the call ends.
pub(in crate::interpreter) fn without_call_leases<T>(
    scope: &mut ElephcEvalScope,
    evaluate: impl FnOnce(&mut ElephcEvalScope) -> T,
) -> T {
    let leases = scope.replace_call_leases(None);
    let result = evaluate(scope);
    scope.replace_call_leases(leases);
    result
}

/// Returns a borrowed variable cell, leased by the current call when compiled code can free it.
pub(in crate::interpreter) fn borrow_scope_cell(
    context: &ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<RuntimeCellHandle>, EvalStatus> {
    let Some(cell) = visible_scope_cell(context, scope, name) else { return Ok(None); };
    if scope.call_leases().is_some() && names_native_global(context, scope, name) {
        let lease = values.retain(cell)?;
        if let Some(leases) = scope.call_leases() { leases.push(lease); }
    }
    Ok(Some(cell))
}

/// Tells whether a name reads compiled program-global storage, directly or through an alias.
fn names_native_global(context: &ElephcEvalContext, scope: &ElephcEvalScope, name: &str) -> bool {
    let Some(global_name) = eval_global_target(context, scope, name) else {
        return scope.is_native_global(name);
    };
    match context.global_scope_ptr() {
        Some(global) if !std::ptr::eq(global, scope) => {
            // SAFETY: the context only publishes a global scope while its owner is alive.
            unsafe { global.as_ref() }.is_some_and(|global| global.is_native_global(global_name))
        }
        _ => scope.is_native_global(global_name),
    }
}

/// Returns the eval-visible entry for a variable, following `global` aliases.
pub(in crate::interpreter) fn scope_entry(
    context: &ElephcEvalContext,
    scope: &ElephcEvalScope,
    name: &str,
) -> Option<ScopeEntry> {
    let Some(global_name) = eval_global_target(context, scope, name) else {
        return scope.entry(name);
    };
    let Some(global_scope) = context.global_scope_ptr() else {
        return scope.entry(name);
    };
    let current_scope = scope as *const ElephcEvalScope as *mut ElephcEvalScope;
    if global_scope == current_scope {
        return scope.entry(global_name);
    }
    unsafe {
        global_scope
            .as_ref()
            .and_then(|scope| scope.entry(global_name))
    }
}

/// Returns the eval-visible cell for a variable, following `global` aliases.
pub(in crate::interpreter) fn visible_scope_cell(
    context: &ElephcEvalContext,
    scope: &ElephcEvalScope,
    name: &str,
) -> Option<RuntimeCellHandle> {
    scope_entry(context, scope, name)
        .filter(|entry| entry.flags().is_visible())
        .map(ScopeEntry::cell)
        .map(RuntimeCellHandle::borrowed)
}

/// Validates a variable write and consumes owned input on rejection, following global aliases.
pub(in crate::interpreter) fn set_scope_cell(
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    name: impl Into<String>,
    cell: RuntimeCellHandle,
    ownership: ScopeCellOwnership,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    let name = name.into();
    if let Err(status) = validate_generic_local_contracts(scope, &name, cell, context, values) {
        if ownership == ScopeCellOwnership::Owned { let _ = eval_release_value(context, values, cell); }
        return Err(status);
    }
    let result = set_scope_cell_unchecked(context, scope, name, cell, ownership, values);
    if result.is_err() && ownership == ScopeCellOwnership::Owned { let _ = eval_release_value(context, values, cell); }
    result
}

/// Marks an in-place write in the scope that actually owns the visible binding.
pub(in crate::interpreter) fn mark_scope_binding_changed(
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, name: &str,
) -> Result<(), EvalStatus> {
    if let Some(global) = eval_superglobal_scope(context, scope, name) {
        unsafe { global.as_mut() }.ok_or(EvalStatus::RuntimeFatal)?.mark_reference_changed(name);
    } else if let Some(global_name) = scope.global_alias_target(name).map(str::to_string) {
        let global = context.global_scope_ptr().ok_or(EvalStatus::RuntimeFatal)?;
        if global == scope as *mut ElephcEvalScope {
            scope.mark_reference_changed(&global_name);
        } else {
            unsafe { global.as_mut() }.ok_or(EvalStatus::RuntimeFatal)?.mark_reference_changed(&global_name);
        }
    } else {
        scope.mark_reference_changed(name);
    }
    Ok(())
}

/// Applies a validated write without repeating the destination's contract checks.
fn set_scope_cell_unchecked(
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, name: String,
    cell: RuntimeCellHandle, ownership: ScopeCellOwnership, values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    if let Some(reference) = visible_scope_cell(context, scope, &name) {
        if values.is_reference(reference)? {
            if reference == cell {
                mark_scope_binding_changed(context, scope, &name)?;
                return Ok(Vec::new());
            }
            let previous = values.reference_replace(reference, cell)?;
            context.copy_array_metadata(cell, reference);
            mark_scope_binding_changed(context, scope, &name)?;
            let mut released = vec![previous];
            if ownership == ScopeCellOwnership::Owned { released.push(cell); }
            return Ok(released);
        }
    }
    update_scope_cell(context, scope, name, |scope, name| {
        scope.set_respecting_references(name, cell, ownership)
    })
}

/// Stores a fresh owner through an assignment (`$x = ...`, `$x++`): a declared scalar local
/// first converts the value like a parameter of its type (`coerce_declared_scalar_local`), as
/// AOT code does for the same store. Other scope writes (`foreach`, reference write-back) only
/// validate, matching AOT, which does not convert them either. Consumes `cell` on failure.
pub(in crate::interpreter) fn assign_owned_scope_cell(
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    name: String,
    cell: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    let cell = match coerce_declared_scalar_local_contracts(scope, &name, cell, true, context, values) {
        Ok(converted) => converted.unwrap_or(cell),
        Err(status) => {
            let _ = eval_release_value(context, values, cell);
            return Err(status);
        }
    };
    set_owned_scope_cell(context, scope, name, cell, values)
}

/// Consumes a fresh owner on success or failure, balancing identical local and global aliases.
pub(in crate::interpreter) fn set_owned_scope_cell(
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    name: String,
    cell: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    if let Err(status) = validate_generic_local_contracts(scope, &name, cell, context, values) {
        let _ = eval_release_value(context, values, cell);
        return Err(status);
    }
    let result = (|| {
        if let Some(reference) = visible_scope_cell(context, scope, &name) {
            if values.is_reference(reference)? {
                let same_owner = reference == cell;
                let mut replaced = set_scope_cell_unchecked(context, scope, name, cell, ScopeCellOwnership::Owned, values)?;
                if same_owner { replaced.push(cell); }
                return Ok(replaced);
            }
        }
        update_scope_cell(context, scope, name, |scope, name| {
            scope.set_owned_respecting_references(name, cell)
        })
    })();
    if result.is_err() { let _ = eval_release_value(context, values, cell); }
    result
}

/// Applies a storage mutation to the actual scope behind a local or global alias.
fn update_scope_cell(
    context: &ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    name: String,
    update: impl FnOnce(&mut ElephcEvalScope, String) -> Vec<RuntimeCellHandle>,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    if let Some(global) = eval_superglobal_scope(context, scope, &name) {
        let global = unsafe { global.as_mut() }.ok_or(EvalStatus::RuntimeFatal)?;
        return Ok(update(global, name));
    }
    if let Some(global_name) = scope.global_alias_target(&name).map(str::to_string) {
        let Some(global_scope) = context.global_scope_ptr() else {
            return Err(EvalStatus::RuntimeFatal);
        };
        let current_scope = scope as *mut ElephcEvalScope;
        if global_scope == current_scope {
            return Ok(update(scope, global_name));
        }
        let Some(global_scope) = (unsafe { global_scope.as_mut() }) else {
            return Err(EvalStatus::RuntimeFatal);
        };
        return Ok(update(global_scope, global_name));
    }
    Ok(update(scope, name))
}

/// Creates a PHP reference alias between two eval-visible variable names.
pub(in crate::interpreter) fn set_reference_alias(
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    target: &str,
    source: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    if let Some(declared) = scope.local_type(target).cloned() {
        let current = visible_scope_cell(context, scope, source);
        let value = current.map_or_else(|| values.null(), Ok)?;
        let checked = validate_generic_local(&declared, target, value, context, values);
        if current.is_none() { let released = eval_release_value(context, values, value); checked.and(released)?; }
        else { checked?; }
    }
    let mut types = generic_local_contracts(scope, source, context);
    if let Some(declared) = scope.local_type(target).filter(|ty| !types.contains(ty)) { types.push(declared.clone()); }
    if !types.is_empty() {
        if let Some(reference) = eval_persistent_variable_reference(source, context, scope, values)? {
            context.bind_local_reference_types(reference, &types);
        }
    }
    if let Some(global_name) = scope.global_alias_target(source).map(str::to_string) {
        scope.mark_global_alias_to(target.to_string(), global_name);
        return Ok(Vec::new());
    }
    if eval_superglobal_scope(context, scope, source).is_some() {
        scope.mark_global_alias_to(target.to_string(), source.to_string());
        return Ok(Vec::new());
    }
    if target != source && (scope.is_native_global(target) || scope.is_native_global(source)) {
        return bind_native_global_reference(context, scope, target, source, values);
    }
    let (cell, ownership) = scope_entry(context, scope, source)
        .filter(|entry| entry.flags().is_visible())
        .map_or_else(
            || values.null().map(|cell| (cell, ScopeCellOwnership::Owned)),
            |entry| Ok((entry.cell(), entry.flags().ownership)),
        )?;
    if values.is_reference(cell)? { context.bind_local_reference_types(cell, &types); }
    Ok(scope.set_reference(target.to_string(), source.to_string(), cell, ownership))
}

/// Aliases two names of a scope when compiled code owns the storage of at least one of them.
///
/// The scope's own alias groups share one lease that only this crate moves around, so the binding
/// goes through a persistent reference cell both names own. Compiled stores follow such a cell.
fn bind_native_global_reference(
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, target: &str, source: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<Vec<RuntimeCellHandle>, EvalStatus> {
    let reference = eval_persistent_variable_reference(source, context, scope, values)?
        .ok_or(EvalStatus::UnsupportedConstruct)?;
    let reference = values.retain(reference)?;
    // Leave the target's previous reference set before joining the new one.
    let mut replaced: Vec<_> = scope.unset_respecting_references(target).into_iter().collect();
    replaced.extend(scope.set(target, reference, ScopeCellOwnership::Owned));
    Ok(replaced)
}

/// Unsets a variable, removing only the local alias when the name is a `global` alias.
///
/// A superglobal is different: PHP unsets the global itself from any scope, so it is unset in
/// the same global scope its reads and writes resolve through, and recorded so that no later
/// fragment re-creates it. The released cell, if this scope owned one, goes to the caller.
pub(in crate::interpreter) fn unset_scope_cell(
    context: &ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    name: impl Into<String>,
) -> Option<RuntimeCellHandle> {
    let name = name.into();
    if scope.is_global_alias(&name) {
        scope.clear_global_alias(&name);
        return scope.unset_respecting_references(name);
    }
    note_superglobal_unset(&name);
    if let Some(global) = eval_superglobal_scope(context, scope, &name) {
        return unsafe { global.as_mut() }?.unset_respecting_references(name);
    }
    scope.unset_respecting_references(name)
}

/// Marks variables as aliases to the context global scope for later reads/writes.
pub(in crate::interpreter) fn execute_global_stmt(
    vars: &[String],
    context: &ElephcEvalContext,
    scope: &mut ElephcEvalScope,
) -> Result<(), EvalStatus> {
    if context.global_scope_ptr().is_none() {
        return Err(EvalStatus::RuntimeFatal);
    }
    for name in vars {
        scope.mark_global_alias(name.clone());
    }
    Ok(())
}

/// Releases activation-owned cells after return, throw, static, and by-reference values escape.
pub(in crate::interpreter) fn finish_activation_scope(
    scope: &mut ElephcEvalScope,
    result: Result<RuntimeCellHandle, EvalStatus>,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut cleanup = Ok(());
    for value in scope.drain_owned_cells() {
        if let Err(status) = eval_release_value(context, values, value) {
            cleanup = Err(status);
        }
    }
    match (result, cleanup) {
        (Ok(value), Err(status)) => {
            let _ = eval_release_value(context, values, value);
            Err(status)
        }
        (Err(status), _) => Err(status),
        (Ok(value), Ok(())) => Ok(value),
    }
}
