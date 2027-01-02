//! Purpose:
//! Keeps an array alive while a native sort reads it and runs PHP comparisons.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::arrays` sort lowerings.
//!
//! Key details:
//! - A comparison can call `__toString()`, which can overwrite the sorted variable.
//! - The extra reference sits in an exception guard, so a throwing comparison releases it.
//! - Hold and release must be emitted at the same temporary-stack depth.
//! - The release rewinds the array's internal pointer, since the array can be gone after it.

use super::*;
use crate::codegen::lower_inst::receiver_place::ReceiverPlace;
use crate::codegen_support::try_handlers::{
    EXCEPTION_GUARD_OWNER_OFFSET, EXCEPTION_GUARD_SLOT_SIZE,
};

/// Publishes the split receiver before a sort whose comparisons can throw.
///
/// A raw local takes the value's owner instead of retaining it, so a throw leaves no extra
/// reference behind. Returns whether `retain_receiver_after_callback` is owed once the sorter
/// is back. Other receivers publish as after any consuming split.
pub(super) fn publish_before_comparisons(
    ctx: &mut FunctionContext<'_>,
    receiver: &ReceiverPlace,
    array: ValueId,
) -> Result<bool> {
    if matches!(receiver, ReceiverPlace::Local(_)) {
        return receiver.store_back_value_before_callback(ctx, array);
    }
    receiver.store_back_after_consuming_split(ctx, array)?;
    Ok(false)
}

/// Takes an extra reference on `array` and publishes it to the unwinder.
pub(super) fn emit_hold_sort_source(ctx: &mut FunctionContext<'_>, array: ValueId) -> Result<()> {
    let array_ty = ctx.load_value_to_result(array)?;
    emit_hold_result(ctx, &array_ty.codegen_repr());
    Ok(())
}

/// Takes an extra reference on the `ty` value in the result register and guards it.
pub(super) fn emit_hold_result(ctx: &mut FunctionContext<'_>, ty: &PhpType) {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_incref_if_refcounted(ctx.emitter, ty);
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_reserve_temporary_stack(ctx.emitter, EXCEPTION_GUARD_SLOT_SIZE);
    abi::emit_guard_owned_at_stack(ctx.emitter, result, "__rt_exception_release_owned", 0);
}

/// Rewinds the held array, then detaches the innermost guard and releases its reference.
pub(super) fn emit_release_sort_source(ctx: &mut FunctionContext<'_>) {
    let result = abi::int_result_reg(ctx.emitter);
    // -- the hold may be the last owner, so rewind the sorted array before dropping it --
    let arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg, EXCEPTION_GUARD_OWNER_OFFSET);
    abi::emit_call_label(ctx.emitter, "__rt_array_cursor_compact");
    ctx.sort_source_rewound = true;
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, EXCEPTION_GUARD_OWNER_OFFSET);
    // -- retire the guard, then release the held source --
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_unguard_owned_at_stack(ctx.emitter, 16);
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_release_temporary_stack(ctx.emitter, EXCEPTION_GUARD_SLOT_SIZE);
    abi::emit_call_label(ctx.emitter, "__rt_sort_release_source");
}

/// Loads the innermost held value into the result register.
pub(super) fn emit_load_held(ctx: &mut FunctionContext<'_>) {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, result, EXCEPTION_GUARD_OWNER_OFFSET);
}

/// Runs a slot sorter, whose arguments are already loaded, while holding `array`.
///
/// The hold clobbers the argument registers, so the array is reloaded before `sort`.
pub(super) fn emit_held_slot_sort(
    ctx: &mut FunctionContext<'_>,
    array: ValueId,
    sort: impl FnOnce(&mut FunctionContext<'_>) -> Result<()>,
) -> Result<()> {
    emit_hold_sort_source(ctx, array)?;
    ctx.load_value_to_reg(array, abi::int_arg_reg_name(ctx.emitter.target, 0))?;
    sort(ctx)?;
    emit_release_sort_source(ctx);
    Ok(())
}
