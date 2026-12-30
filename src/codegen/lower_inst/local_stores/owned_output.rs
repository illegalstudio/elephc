//! Purpose:
//! Publishes owned builtin outputs before retiring their previous local or reference payload.
//!
//! Called from:
//! - Native PCNTL status, usage and signal-array output lowerers.
//!
//! Key details:
//! - Runtime representation flags select raw or reference storage at publication.
//! - Reference stores preserve an existing persistent PHPRef's child identity.

use super::*;
use elephc_memoir::{cleanup::NativeOwnerRelease, reference_cells::frame_cells};

/// Consumes the current owned result and atomically replaces one builtin output destination.
pub(in crate::codegen) fn publish_current_owned_output(
    ctx: &mut FunctionContext<'_>, slot: LocalSlotId, produced_type: &PhpType,
) -> Result<()> {
    let ty = ctx.local_php_type(slot)?.codegen_repr();
    let dynamic = ctx.local_ref_cell_representation_is_dynamic(slot);
    let raw = dynamic.then(|| ctx.next_label("owned_output_raw"));
    let done = dynamic.then(|| ctx.next_label("owned_output_done"));
    if let Some(raw) = &raw {
        let state = ctx.ref_cell_state(slot).ok_or_else(||
            CodegenIrError::invalid_module("dynamic output has no reference-state flag"))?;
        let scratch = abi::secondary_scratch_reg(ctx.emitter);
        state.emit_branch_if_raw(ctx.emitter, scratch, raw);
    }
    if ctx.local_stores_ref_cell_pointer(slot) {
        let payload = ctx.ref_cell_payload_type(slot)?.codegen_repr();
        if payload != PhpType::Mixed && payload != produced_type.codegen_repr() {
            return Err(CodegenIrError::unsupported(format!(
                "builtin output {:?} cannot retype a native reference with {:?} payload", produced_type, payload,
            )));
        }
        if payload == PhpType::Mixed && ty != PhpType::Mixed {
            crate::codegen::emit_box_current_owned_value_as_mixed(ctx.emitter, produced_type);
        } else {
            coerce_ref_cell_store_value(ctx, &ty, &payload)?;
        }
        publish_current_ref_cell_value(ctx, slot, &payload, RefCellStorePrevious::RetireAcquired)?;
        if let Some(done) = &done { abi::emit_jump(ctx.emitter, done); }
    }
    if let Some(raw) = &raw { ctx.emitter.label(raw); }
    if !ctx.local_ref_cell_representation_is_definite(slot) {
        if matches!(ty, PhpType::Str | PhpType::Callable) || ty.is_refcounted() {
            let offset = ctx.local_offset(slot)?;
            let shape = native_reference_payload_shape(ctx.emitter, &ty);
            let release = match ty {
                PhpType::Str => NativeOwnerRelease::String,
                PhpType::Callable => NativeOwnerRelease::Callable,
                _ => NativeOwnerRelease::Dynamic,
            };
            frame_cells::emit_publish_raw_output(
                ctx, |ctx| ctx.emitter, offset, shape, release,
                |ctx| ctx.store_current_result_to_local(slot),
            )?;
        } else {
            ctx.store_current_result_to_local(slot)?;
        }
    }
    if let Some(done) = &done { ctx.emitter.label(done); }
    Ok(())
}
