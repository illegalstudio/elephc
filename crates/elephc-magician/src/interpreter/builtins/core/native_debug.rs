//! Purpose:
//! Owns native SimpleXML debug snapshots and shared recursion guards during eval.
//!
//! Called from:
//! - The eval print_r and var_dump object renderers.
//!
//! Key details:
//! - Hook exceptions are terminal, while projection diagnostics stay catchable.
//! - Snapshot cells, entry cells, and native guard depths are retired on every exit.

use super::super::super::*;
use crate::runtime_hooks::owner_frames::{
    RuntimeOwnerSlot, StagedRuntimeOwners, with_runtime_owners,
};

/// Borrows the receiver while protecting a complete nested rendering operation.
pub(super) fn with_guard<V: RuntimeValueOps>(
    object: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    render: impl FnOnce(&mut ElephcEvalContext, &mut V) -> Result<(), EvalStatus>,
) -> Result<(), EvalStatus> {
    let depth = values.debug_guard_push(object)?;
    let result = render(context, values);
    let restored = match depth {
        Some(depth) => values.debug_guard_restore(depth),
        None => Ok(()),
    };
    result.and(restored)
}

/// Dispatches the PHP hook through eval, projects its result, and owns the rendering hash.
pub(super) fn with_projection<V: RuntimeValueOps>(
    object: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut V,
    render: impl FnOnce(RuntimeCellHandle, &mut ElephcEvalContext, &mut V) -> Result<(), EvalStatus>,
) -> Result<(), EvalStatus> {
    let info = match values.operator_method_call(object, "__debugInfo", vec![]) {
        Ok(info) => info,
        Err(EvalStatus::UncaughtThrowable) => {
            return hook_failed(context, values);
        }
        Err(status) => return Err(status),
    };
    let hash = with_eval_cell_replacement(info, context, values, |info, context, values| {
        project_info(object, info, context, values).map(Some)
    })?.ok_or(EvalStatus::RuntimeFatal)?;
    with_consumed_eval_cell(hash, context, values, render)
}

/// Shares native warning formatting while retaining the original error until the fatal boundary.
fn hook_failed(
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let error = RuntimeOwnerSlot::empty();
    error.replace(context.take_pending_throw());
    with_runtime_owners(&error, || {
        if !error.is_empty() {
            let _ = warn_hook_failure(error.borrowed(), context, values);
        }
        let fatal = values.fatal(elephc_builtin_contract::NATIVE_DEBUG_INFO_FATAL);
        // Native fatal exits here. Embedders may return an error and still need to retire the owner.
        let released = error
            .take_optional()
            .map_or(Ok(()), |error| eval_release_value(context, values, error));
        fatal.and(released)?;
        Err(EvalStatus::RuntimeFatal)
    })
}

/// Formats eval-defined exception names without consulting the native parent class id.
fn warn_hook_failure(
    error: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    let identity = super::print_r::eval_debug_object_identity(error, values);
    let name = super::print_r::eval_debug_object_class_name(error, identity, context, values)?;
    let class = values.string(&name)?;
    let warning = with_eval_cell_replacement(class, context, values, |class, _, values| {
        values.operator_static_call(
            "SimpleXMLElement", "__elephc_debug_warning", vec![error.borrowed(), class],
        ).map(Some)
    })?.ok_or(EvalStatus::RuntimeFatal)?;
    eval_release_value(context, values, warning)
}

/// Supplies the interpreter-visible class name for nullable hook diagnostics.
fn project_info(
    object: RuntimeCellHandle,
    info: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let identity = super::print_r::eval_debug_object_identity(object, values);
    let class_name = super::print_r::eval_debug_object_class_name(object, identity, context, values)?;
    let class = values.string(&class_name)?;
    with_eval_cell_replacement(class, context, values, |class, _, values| {
        values.operator_static_call(
            "SimpleXMLElement", "__elephc_debug_project", vec![info.borrowed(), class],
        ).map(Some)
    })?.ok_or(EvalStatus::RuntimeFatal)
}

/// Owns each acquired snapshot key and value until their nested rendering has finished.
pub(super) fn with_entry<V: RuntimeValueOps>(
    hash: RuntimeCellHandle,
    position: usize,
    context: &mut ElephcEvalContext,
    values: &mut V,
    render: impl FnOnce(RuntimeCellHandle, RuntimeCellHandle, &mut ElephcEvalContext, &mut V) -> Result<(), EvalStatus>,
) -> Result<(), EvalStatus> {
    let owners = StagedRuntimeOwners::default();
    with_runtime_owners(&owners, || {
        let result = (|| {
            let key = owners.stage(values.array_iter_key(hash, position)?);
            let element = owners.stage(values.array_get(hash, key.borrowed())?);
            render(
                key.borrowed(),
                element.borrowed(),
                context,
                values,
            )
        })();
        owners.release(result, |cell| eval_release_value(context, values, cell))
    })
}

/// Streams the accumulated var_dump prefix before an observable user hook runs.
pub(super) fn flush(
    output: &mut Vec<u8>,
    values: &mut impl RuntimeValueOps,
) -> Result<(), EvalStatus> {
    if output.is_empty() { return Ok(()); }
    let result = values.echo_bytes(output);
    output.clear();
    result
}
