//! Purpose:
//! Reaches global variables through `$GLOBALS`.
//!
//! Called from:
//! - Expression dispatch for `$GLOBALS[...]` and a bare `$GLOBALS`, statement dispatch for
//!   writes and `unset()`, and by-reference argument binding.
//!
//! Key details:
//! - A write binds a hidden local to the global, the way `global` does, so every ordinary
//!   write path applies to it.
//! - A bare `$GLOBALS` is a copy of the global symbol table, as in PHP 8.1.

use super::*;
use crate::interpreter::builtins::collection_builder::EvalArrayBuilder;

/// Returns the scope holding PHP's global variables: the fragment's own scope at top level.
pub(in crate::interpreter) fn global_scope_of(
    context: &ElephcEvalContext, scope: &mut ElephcEvalScope,
) -> *mut ElephcEvalScope {
    context.global_scope_ptr().unwrap_or(scope as *mut ElephcEvalScope)
}

/// Reads one global variable by its runtime name, warning when a plain read finds none.
pub(super) fn eval_global_read(
    name: &EvalExpr, quiet: bool, context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let name = eval_dynamic_member_name(name, context, scope, values)?;
    let global = global_scope_of(context, scope);
    let global = unsafe { global.as_ref() }.ok_or(EvalStatus::RuntimeFatal)?;
    match visible_scope_cell(context, global, &name) {
        Some(value) => copy_scope_value(value, context, values),
        None => {
            if !quiet {
                values.warning(&format!("Warning: Undefined global variable ${name}\n"))?;
            }
            values.null()
        }
    }
}

/// Copies the visible global variables into the array a bare `$GLOBALS` yields.
pub(super) fn eval_globals_array(
    context: &mut ElephcEvalContext, scope: &mut ElephcEvalScope, values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let global = global_scope_of(context, scope);
    let global = unsafe { global.as_mut() }.ok_or(EvalStatus::RuntimeFatal)?;
    let entries = global.visible_entries();
    let by_ref = |name: &str| global.entry(name).is_some_and(|entry| entry.flags().by_ref);
    // A variable another name refers to stays shared with the copy, as in PHP.
    let aliased = entries
        .iter()
        .filter(|(name, value)| {
            by_ref(name) && entries.iter().any(|(other, cell)| other != name && cell == value && by_ref(other))
        })
        .map(|(name, _)| name.clone())
        .collect::<std::collections::HashSet<_>>();
    let array = values.assoc_new(entries.len())?;
    context.clear_array_metadata(array);
    // The builder releases the copy, and each pending cell, when a later entry fails.
    let mut copy = EvalArrayBuilder::from_owned(values, array);
    for (name, value) in entries {
        if name.starts_with('\0') || name == "GLOBALS"
            || untouched_superglobal(&name, value, context, copy.values())?
        {
            continue;
        }
        copy.entry(
            |values| {
                let shared = if aliased.contains(&name) {
                    eval_persistent_variable_reference(&name, context, global, values)?
                } else if values.is_reference(value)? && values.reference_is_shared(value)? {
                    Some(value)
                } else {
                    None
                };
                match shared {
                    Some(cell) => values.retain(cell),
                    None => copy_scope_value(value, context, values),
                }
            },
            |values, _| values.string(&name),
        )?;
    }
    Ok(copy.finish())
}

/// Reports whether `name` is an `_ENV` or `_REQUEST` that PHP would not have created.
///
/// PHP creates them only for code that names them, while the program seeds them for any code
/// it might evaluate, so one that no fragment names and nothing wrote is left out.
fn untouched_superglobal(
    name: &str, value: RuntimeCellHandle, context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<bool, EvalStatus> {
    if !matches!(name, "_ENV" | "_REQUEST") || context.names_superglobal(name) {
        return Ok(false);
    }
    if values.type_tag(value)? == EVAL_TAG_NULL {
        return Ok(true);
    }
    if name == "_REQUEST" {
        return Ok(values.is_array_like(value)? && values.array_len(value)? == 0);
    }
    let environment = eval_getenv_all_result(values)?;
    let unchanged = values.compare(EvalBinOp::StrictEq, value, environment);
    let released = values.release(environment);
    let unchanged = unchanged?;
    released?;
    let truthy = values.truthy(unchanged);
    values.release(unchanged)?;
    truthy
}
