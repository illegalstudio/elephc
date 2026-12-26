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
    if let Err(status) = require_lasting_globals_write(&name, context, scope, values) {
        if ownership == ScopeCellOwnership::Owned { let _ = eval_release_value(context, values, cell); }
        return Err(status);
    }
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
    if let Err(status) = require_lasting_globals_write(&name, context, scope, values) {
        let _ = eval_release_value(context, values, cell);
        return Err(status);
    }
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
    require_lasting_globals_write(source, context, scope, values)?;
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
    let mut source = source;
    let global_name = scope.global_alias_target(source).map(str::to_string);
    if global_name.is_some() && visible_scope_cell(context, scope, source).is_none() {
        // Taking a reference defines a missing variable as null.
        let null = values.null()?;
        for replaced in set_scope_cell(context, scope, source.to_string(), null, ScopeCellOwnership::Owned, values)? {
            eval_release_value(context, values, replaced)?;
        }
    }
    if let Some(global_name) = &global_name {
        let same_scope = context.global_scope_ptr() == Some(scope as *mut ElephcEvalScope);
        if !same_scope || !crate::eval_ir::is_globals_variable(source) {
            scope.mark_global_alias_to(target.to_string(), global_name.clone());
            return Ok(Vec::new());
        }
        // At the top level `$GLOBALS['x']` is `$x` of this scope, so bind an ordinary reference.
        source = global_name;
    }
    if eval_superglobal_scope(context, scope, source).is_some() {
        scope.mark_global_alias_to(target.to_string(), source.to_string());
        return Ok(Vec::new());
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

/// Unsets a variable and releases the cell its scope owned.
///
/// PHP references outlive the variable they were taken from: after `unset($GLOBALS['x'])` a local
/// bound to `$x` keeps the old value and no longer follows a new `$x`.
pub(in crate::interpreter) fn eval_unset_variable(
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    name: &str,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if crate::eval_ir::is_globals_variable(name) {
        if let Some(global_name) = scope.global_alias_target(name).map(str::to_string) {
            detach_global_references(&global_name, context, scope, values)?;
        }
    }
    if let Some(replaced) = unset_scope_cell(context, scope, name) {
        eval_release_value(context, values, replaced)?;
    }
    Ok(())
}

/// Keeps the variables of `scope` that alias `global_name` bound together once it is removed.
///
/// They follow another global of the same reference group when there is one. Otherwise they become
/// a local reference group that owns its own lease on the value. Aliases held by the frames of
/// callers are out of reach here and still resolve by name.
fn detach_global_references(
    global_name: &str,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let Some(global) = context.global_scope_ptr() else { return Ok(()); };
    let same_scope = global == scope as *mut ElephcEvalScope;
    let aliases = scope.aliases_of_global(global_name).into_iter()
        .filter(|alias| !crate::eval_ir::is_globals_variable(alias))
        .filter(|alias| !(same_scope && alias == global_name))
        .collect::<Vec<_>>();
    let Some((first, others)) = aliases.split_first() else { return Ok(()); };
    let (cell, survivor) = {
        let global = if same_scope { &*scope } else { unsafe { global.as_ref() }.ok_or(EvalStatus::RuntimeFatal)? };
        (global.visible_cell(global_name), global.other_reference_name(global_name))
    };
    if let Some(survivor) = survivor {
        for alias in &aliases { scope.mark_global_alias_to(alias.clone(), survivor.clone()); }
        return Ok(());
    }
    let cell = match cell { Some(cell) => values.retain(cell)?, None => values.null()? };
    for alias in &aliases {
        scope.clear_global_alias(alias);
        // A local value the alias shadowed is unreachable once the alias was bound.
        if let Some(stale) = scope.unset_respecting_references(alias.clone()) {
            eval_release_value(context, values, stale)?;
        }
    }
    scope.set(first.clone(), cell, ScopeCellOwnership::Owned);
    for alias in others {
        scope.set_reference(alias.clone(), first.clone(), cell, ScopeCellOwnership::Owned);
    }
    Ok(())
}

/// Unsets a variable, removing only the local alias when the name is a `global` alias.
///
/// A superglobal is different: PHP unsets the global itself from any scope, so it is unset in
/// the same global scope its reads and writes resolve through, and recorded so that no later
/// fragment re-creates it. The released cell, if this scope owned one, goes to the caller.
fn unset_scope_cell(
    context: &ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    name: impl Into<String>,
) -> Option<RuntimeCellHandle> {
    let name = name.into();
    if crate::eval_ir::is_globals_variable(&name) {
        // `unset($GLOBALS['x'])` removes the global itself, not a local alias of it.
        let global_name = scope.global_alias_target(&name)?.to_string();
        note_superglobal_unset(&global_name);
        let global = context.global_scope_ptr()?;
        if global == scope as *mut ElephcEvalScope {
            return scope.unset_respecting_references(global_name);
        }
        return unsafe { global.as_mut() }?.unset_respecting_references(global_name);
    }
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

/// Refuses an access to the global `name` through `$GLOBALS` that cannot reach the program's own.
///
/// Compiled code keeps a top-level variable in main's frame when nothing visible to the compiler
/// shares it. A fragment whose source is known only at run time can still name it from a function.
///
/// Compiled code can call a function, method or closure an earlier fragment declared. The eval
/// global scope is then a stale copy, or already freed: nothing carries a write back to the
/// program's globals, so the access must fail instead of losing it.
fn require_reachable_globals(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if context.in_eval_execution() {
        let global = context.global_scope_ptr();
        // The frame that installed the scope is alive while its `eval()` call executes.
        if global.and_then(|global| unsafe { global.as_ref() })
            .is_some_and(|global| global.is_unreachable_global(name))
        {
            return throw_unshared_global(name, context, values);
        }
        return Ok(());
    }
    throwables::eval_throw_error(
        "$GLOBALS is not available in code declared by eval() when compiled code calls it",
        context,
        values,
    )
}

/// Refuses a write through the `$GLOBALS` element variable `name` that no later code could see.
///
/// Besides an unreachable global, that is one the compiler never saw, created from a function: the
/// eval global scope of a function call ends with the call. Other variables always pass.
pub(in crate::interpreter) fn require_lasting_globals_write(
    name: &str,
    context: &mut ElephcEvalContext,
    scope: &ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if !crate::eval_ir::is_globals_variable(name) { return Ok(()); }
    let Some(global) = scope.global_alias_target(name).map(str::to_string) else { return Ok(()); };
    require_reachable_globals(&global, context, values)?;
    let lost = context.global_scope_ptr().and_then(|global_scope| unsafe { global_scope.as_ref() })
        .is_some_and(|global_scope| global_scope.loses_global_write(&global));
    if lost { return throw_unshared_global(&global, context, values); }
    Ok(())
}

/// Throws the `Error` for a global that this `eval()` call has no shared storage for.
fn throw_unshared_global<T>(
    name: &str,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<T, EvalStatus> {
    // PHP does not allow a superglobal in a `global` statement.
    let example = if EVAL_SUPERGLOBALS.contains(&name) {
        format!("isset(${name});")
    } else {
        format!("global ${name};")
    };
    let message = format!(
        "$GLOBALS['{name}'] is not shared with this eval() call; name it in compiled code, \
         for example with `{example}`",
    );
    throwables::eval_throw_error(&message, context, values)
}

/// Evaluates a `$GLOBALS` key to the name of the global it selects.
pub(in crate::interpreter) fn eval_globals_key(
    key: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    let key = eval_owned_expr(key, context, scope, values)?;
    let name = globals_key_name(key, context, values);
    let released = eval_release_value(context, values, key);
    let name = name.and_then(|name| released.map(|()| name))?;
    require_reachable_globals(&name, context, values)?;
    Ok(name)
}

/// Converts a `$GLOBALS` key to a global's name by PHP's array-key rules, not string conversion.
///
/// `false` selects `0` and `1.5` selects `1`. PHP refuses arrays and objects as keys, so an object
/// with `__toString()` never names a global.
fn globals_key_name(
    key: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<String, EvalStatus> {
    match values.type_tag(key)? {
        EVAL_TAG_NULL => Ok(String::new()),
        EVAL_TAG_STRING => {
            Ok(elephc_builtin_contract::string_literal::variable_name(&values.string_bytes(key)?))
        }
        EVAL_TAG_INT | EVAL_TAG_FLOAT | EVAL_TAG_BOOL | EVAL_TAG_RESOURCE => {
            Ok(eval_int_value(key, values)?.to_string())
        }
        _ => {
            let given = throwables::eval_given_type_name(key, context, values)?;
            let message = format!("Cannot access offset of type {given} on array");
            throwables::eval_throw_type_error(&message, context, values)
        }
    }
}

/// Evaluates a `$GLOBALS` key to the variable that stands for the element.
pub(in crate::interpreter) fn eval_globals_entry_variable(
    key: &EvalExpr,
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalExpr, EvalStatus> {
    let name = eval_globals_key(key, context, scope, values)?;
    Ok(EvalExpr::LoadVar(crate::eval_ir::globals_entry_variable(&name)))
}

/// Builds PHP's warning for a read of an undefined variable or `$GLOBALS` element.
pub(in crate::interpreter) fn undefined_variable_warning(name: &str) -> String {
    match crate::eval_ir::globals_entry_name(name) {
        Some(global) => format!("Warning: Undefined global variable ${global}\n"),
        None => format!("Warning: Undefined variable ${name}\n"),
    }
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
