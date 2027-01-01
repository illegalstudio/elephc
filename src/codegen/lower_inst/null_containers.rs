//! Purpose:
//! Gives typed array and hash operands PHP's null behaviour: a write creates the container, a
//! builtin or other operation that needs one throws PHP's error.
//!
//! Called from:
//! - `crate::codegen::lower_inst::arrays` and `hashes` (element writes and appends).
//! - `crate::codegen::lower_inst::runtime_functions` (builtin calls).
//!
//! Key details:
//! - The container word is null when it is zero or the in-band sentinel; see
//!   `codegen_support::sentinels`.
//! - Every check first asks `live_container_proof`, so loops filling a fresh array stay unchecked.
//! - A write's operands can sit in caller-saved registers, which the operation expects to read
//!   before its first call. The allocation is therefore bracketed by saves of those registers.
//! - A reference cell and a property must hold the new container before the write runs: their
//!   write-backs retire or compare the previous word. Locals, statics and globals are published by
//!   the write itself.

use crate::codegen::context::FunctionContext;
use crate::codegen::{abi, CodegenIrError, Result};
use crate::ir::{DataId, Instruction, RuntimeFnId, ValueId};
use crate::types::PhpType;

use super::local_stores::RefCellStorePrevious;
use super::receiver_place::ReceiverPlace;

/// Replaces a null write receiver with an empty container of its static type.
pub(super) fn create_null_write_receiver(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    receiver: ValueId,
) -> Result<()> {
    if !may_be_null(ctx, receiver)? {
        return Ok(());
    }
    let live = ctx.next_label("write_receiver_live");
    ctx.load_value_to_result(receiver)?;
    branch_if_live(ctx, &live);
    let saved = operand_registers(ctx, inst, receiver);
    for reg in &saved {
        push_register(ctx, reg);
    }
    let ty = ctx.value_php_type(receiver)?.codegen_repr();
    if matches!(ty, PhpType::AssocArray { .. }) {
        super::hashes::emit_empty_hash(ctx, &ty)?;
    } else {
        super::arrays::emit_empty_array(ctx, &ty, inst)?;
    }
    for reg in saved.iter().rev() {
        pop_register(ctx, reg);
    }
    if let Some(property) = super::objects::in_place_property_container(ctx, receiver)? {
        property.publish_relocated(ctx, receiver)?;
    } else {
        ctx.store_result_value(receiver)?;
        if let ReceiverPlace::RefCell(slot) = ReceiverPlace::resolve(ctx, receiver)? {
            // The cell takes the only reference; nothing else owns the word it replaces.
            for reg in &saved {
                push_register(ctx, reg);
            }
            super::store_value_through_ref_cell_slot(ctx, slot, receiver, &ty, RefCellStorePrevious::Keep)?;
            for reg in saved.iter().rev() {
                pop_register(ctx, reg);
            }
        }
    }
    ctx.emitter.label(&live);
    Ok(())
}

/// Throws PHP's `TypeError` for a null array handed to a builtin that requires one.
pub(super) fn guard_builtin_arrays(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    for (index, operand) in inst.operands.iter().enumerate() {
        let Some(message) = target.null_array_argument_error(index) else {
            continue;
        };
        // `implode()` and `join()` take their array last; `max()` and `min()` take it alone.
        let array_position = match target {
            RuntimeFnId::Implode | RuntimeFnId::Join => index + 1 == inst.operands.len(),
            RuntimeFnId::Max | RuntimeFnId::Min => inst.operands.len() == 1,
            _ => true,
        };
        if !array_position {
            continue;
        }
        // Later arguments run before PHP checks a by-reference array, and can assign it.
        let by_reference = crate::types::builtin_call_sig(target.as_eir())
            .is_some_and(|sig| sig.ref_params.get(index).copied().unwrap_or(false));
        let live = ctx.next_label("array_operand_live");
        if !may_be_null(ctx, *operand)? {
            continue;
        }
        ctx.load_value_to_result(*operand)?;
        branch_if_live(ctx, &live);
        if by_reference {
            reload_receiver(ctx, inst, *operand)?;
            branch_if_live(ctx, &live);
        }
        super::exceptions::emit_type_error(ctx, &message);
        ctx.emitter.label(&live);
    }
    Ok(())
}

/// Lowers the explicit check EIR places before an operation that is not one builtin call.
///
/// PHP raises `Error` for unpacking and `TypeError` for every other use.
pub(super) fn lower_require_array(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    message: DataId,
    unpacking: bool,
) -> Result<()> {
    let array = super::expect_operand(inst, 0)?;
    let message = ctx
        .module
        .data
        .strings
        .get(message.as_raw() as usize)
        .cloned()
        .ok_or_else(|| CodegenIrError::missing_entry("data string", message.as_raw()))?;
    if !may_be_null(ctx, array)? {
        return Ok(());
    }
    let live = ctx.next_label("array_operand_live");
    ctx.load_value_to_result(array)?;
    branch_if_live(ctx, &live);
    // The operands after the array are temporaries the abandoned operation would have released.
    for value in &inst.operands[1..] {
        super::ownership::release_value_if_owned(ctx, *value)?;
    }
    if unpacking {
        super::exceptions::emit_error(ctx, &message);
    } else {
        super::exceptions::emit_type_error(ctx, &message);
    }
    ctx.emitter.label(&live);
    Ok(())
}

/// Branches to `label` when a typed container operand is null; emits nothing when it cannot be.
pub(super) fn branch_if_null(
    ctx: &mut FunctionContext<'_>,
    container: ValueId,
    label: &str,
) -> Result<()> {
    if may_be_null(ctx, container)? {
        ctx.load_value_to_result(container)?;
        crate::codegen::sentinels::emit_branch_if_null_container(
            ctx.emitter,
            abi::int_result_reg(ctx.emitter),
            abi::secondary_scratch_reg(ctx.emitter),
            label,
        );
    }
    Ok(())
}

/// Reads a by-reference array again from its variable, leaving it in the integer result register.
fn reload_receiver(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    receiver: ValueId,
) -> Result<()> {
    let saved = operand_registers(ctx, inst, receiver);
    for reg in &saved {
        push_register(ctx, reg);
    }
    ReceiverPlace::resolve(ctx, receiver)?.reload_local_value(ctx, receiver)?;
    for reg in saved.iter().rev() {
        pop_register(ctx, reg);
    }
    ctx.load_value_to_result(receiver)?;
    Ok(())
}

/// Returns whether `value` is a typed array or hash that is not proven to be live.
fn may_be_null(ctx: &mut FunctionContext<'_>, value: ValueId) -> Result<bool> {
    let ty = ctx.value_php_type(value)?.codegen_repr();
    Ok(matches!(ty, PhpType::Array(_) | PhpType::AssocArray { .. })
        && !ctx.container_is_proven_live(value))
}

/// Falls through when the container in the integer result register is null.
fn branch_if_live(ctx: &mut FunctionContext<'_>, live: &str) {
    let null = ctx.next_label("container_null");
    crate::codegen::sentinels::emit_branch_if_live_container(
        ctx.emitter,
        abi::int_result_reg(ctx.emitter),
        abi::secondary_scratch_reg(ctx.emitter),
        &null,
        live,
    );
}

/// Lists the registers holding the other operands of `inst`, each once.
fn operand_registers(
    ctx: &FunctionContext<'_>,
    inst: &Instruction,
    receiver: ValueId,
) -> Vec<&'static str> {
    let mut registers = Vec::new();
    for operand in inst.operands.iter().filter(|operand| **operand != receiver) {
        if let Some(reg) = ctx.allocation.register_of(*operand) {
            if !registers.contains(&reg) {
                registers.push(reg);
            }
        }
    }
    registers
}

/// Saves one operand register on the temporary stack.
fn push_register(ctx: &mut FunctionContext<'_>, reg: &str) {
    if abi::is_float_register(reg) {
        abi::emit_push_float_reg(ctx.emitter, reg);
    } else {
        abi::emit_push_reg(ctx.emitter, reg);
    }
}

/// Restores one operand register from the temporary stack.
fn pop_register(ctx: &mut FunctionContext<'_>, reg: &str) {
    if abi::is_float_register(reg) {
        abi::emit_pop_float_reg(ctx.emitter, reg);
    } else {
        abi::emit_pop_reg(ctx.emitter, reg);
    }
}
