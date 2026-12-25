//! Purpose:
//! Lowers the operations that share a program global with a PHP reference.
//! The symbol of such a global owns a managed `Mixed` reference cell instead of the box itself,
//! so locals, array elements, properties and closures can retain the very same cell.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//! - Global loads and stores, container write-backs, eval scope synchronization, and the
//!   entry-point initialization of `$argc` and `$argv`.
//!
//! Key details:
//! - The representation is chosen per module: `global_has_reference` answers it for a name, and
//!   every access to the symbol must ask. An unreferenced global keeps its one-word box.
//! - A zero symbol is an unassigned global in both representations; loads read it as null and
//!   stores allocate the cell on demand.
//! - Symbol replacement publishes the new occupant before the old one can run a destructor.

use super::*;
use crate::codegen_support::runtime::reference_cells::follow_mixed_reference_slot;

/// Loads the borrowed boxed value of a referenced global, or zero, into the integer result.
pub(in crate::codegen) fn load_referenced_global(ctx: &mut FunctionContext<'_>, symbol: &str) {
    let result = abi::int_result_reg(ctx.emitter);
    let address = abi::symbol_scratch_reg(ctx.emitter);
    let marker = abi::tertiary_scratch_reg(ctx.emitter);
    let unassigned = ctx.next_label("referenced_global_unassigned");
    let slot = ctx.next_label("referenced_global_slot");
    abi::emit_load_symbol_to_reg(ctx.emitter, result, symbol, 0);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &unassigned);
    abi::emit_reg_move(ctx.emitter, address, result);
    follow_mixed_reference_slot(ctx.emitter, address, result, marker, &slot);
    abi::emit_load_from_address(ctx.emitter, result, address, 0);
    ctx.emitter.label(&unassigned);
}

/// Publishes the owned boxed integer result into a referenced global's cell.
///
/// Leaves the replaced box in the result register, still owned by the caller. Clobbers the
/// caller-saved registers, because the first store of a global allocates its cell.
pub(in crate::codegen) fn exchange_referenced_global(ctx: &mut FunctionContext<'_>, symbol: &str) {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    let address = select_referenced_global_slot(ctx, symbol);
    let value = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, value);
    abi::emit_load_from_address(ctx.emitter, result, address, 0);
    abi::emit_store_to_address(ctx.emitter, value, address, 0);
}

/// Returns the scratch register holding the word that stores a referenced global's box.
///
/// Allocates the cell when nothing assigned the global yet.
pub(in crate::codegen) fn select_referenced_global_slot(
    ctx: &mut FunctionContext<'_>, symbol: &str,
) -> &'static str {
    materialize_global_ref_cell(ctx, symbol);
    let address = abi::symbol_scratch_reg(ctx.emitter);
    let value = abi::secondary_scratch_reg(ctx.emitter);
    let marker = abi::tertiary_scratch_reg(ctx.emitter);
    let slot = ctx.next_label("referenced_global_slot");
    abi::emit_reg_move(ctx.emitter, address, abi::int_result_reg(ctx.emitter));
    follow_mixed_reference_slot(ctx.emitter, address, value, marker, &slot);
    address
}

/// Leaves the global's managed cell in the integer result, creating it around null if needed.
pub(super) fn materialize_global_ref_cell(ctx: &mut FunctionContext<'_>, symbol: &str) {
    let result = abi::int_result_reg(ctx.emitter);
    let present = ctx.next_label("global_reference_present");
    abi::emit_load_symbol_to_reg(ctx.emitter, result, symbol, 0);
    abi::emit_branch_if_int_result_nonzero(ctx.emitter, &present);
    crate::codegen::literal_defaults::emit_boxed_null_literal_to_result(ctx);
    publish_box_as_global_cell(ctx, symbol);
    ctx.emitter.label(&present);
}

/// Moves the owned boxed integer result into a new cell owned by the symbol, and returns it.
pub(in crate::codegen) fn publish_box_as_global_cell(ctx: &mut FunctionContext<'_>, symbol: &str) {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_load_int_immediate(
        ctx.emitter,
        abi::int_arg_reg_name(ctx.emitter.target, 0),
        crate::codegen_support::runtime::reference_cells::payload_tag(&PhpType::Mixed),
    );
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_new");
    let boxed = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, boxed);
    abi::emit_store_to_address(ctx.emitter, boxed, result, 0);
    abi::emit_store_zero_to_address(ctx.emitter, result, 8);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, symbol, 0);
}

/// Acquires an owned lease on the managed cell of a program global.
///
/// The written marker is left alone: main acquires its cells before the first statement.
pub(super) fn lower_acquire_global_ref_cell(
    ctx: &mut FunctionContext<'_>, inst: &Instruction,
) -> Result<()> {
    let data = expect_global_name(inst)?;
    let symbol = ir_global_symbol(ctx.global_name_data(data)?);
    ctx.data.add_comm(symbol.clone(), 8);
    materialize_global_ref_cell(ctx, &symbol);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    store_if_result(ctx, inst)
}

/// Rebinds a program global to an existing reference cell.
///
/// A managed cell is retained as it is; a borrowed `Mixed` slot gets a cell that shares its
/// value. The new cell is published before the previous one is released.
pub(super) fn lower_bind_global_ref_cell(
    ctx: &mut FunctionContext<'_>, inst: &Instruction,
) -> Result<()> {
    let data = expect_global_name(inst)?;
    let name = ctx.global_name_data(data)?.to_string();
    let symbol = ir_global_symbol(&name);
    let result = abi::int_result_reg(ctx.emitter);
    ctx.data.add_comm(symbol.clone(), 8);
    ctx.load_value_to_reg(expect_operand(inst, 0)?, result)?;
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_retain_mixed");
    let previous = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_symbol_to_reg(ctx.emitter, previous, &symbol, 0);
    abi::emit_push_reg(ctx.emitter, previous);
    abi::emit_store_reg_to_symbol(ctx.emitter, result, &symbol, 0);
    super::globals_constants::emit_global_written_marker(ctx, &name, 1);
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_decref_any");
    Ok(())
}

/// Returns the symbol holding the addresses of main's local and owner slots for one global.
///
/// Main's name IS the global, so whoever gives the global a new cell must also move main's
/// binding. The words are zero while main's frame has no such binding.
pub(in crate::codegen) fn main_binding_symbol(name: &str) -> String {
    format!("{}_main_binding", ir_global_symbol(name))
}

/// Publishes main's slots for a global whose cell the current adoption just bound.
pub(super) fn publish_main_global_binding(
    ctx: &mut FunctionContext<'_>, inst: &Instruction,
) -> Result<()> {
    let Some(Immediate::LocalSlotPair { first, second }) = inst.immediate else { return Ok(()); };
    if !ctx.is_main || inst.op != Op::AdoptRefCellPtr {
        return Ok(());
    }
    let cell = expect_operand(inst, 0)?;
    let Some(Immediate::GlobalName(data)) = ctx.function.instructions.iter()
        .find(|source| source.op == Op::AcquireGlobalRefCell && source.result == Some(cell))
        .and_then(|source| source.immediate.clone())
    else {
        return Ok(());
    };
    let name = ctx.global_name_data(data)?.to_string();
    // `$alias = &$GLOBALS['name']` adopts the same cell, but only the global's own name follows it.
    let adopts_own_name = ctx.function.locals.iter()
        .any(|local| local.id == first && local.name.as_deref() == Some(name.as_str()));
    if !adopts_own_name {
        return Ok(());
    }
    let symbol = main_binding_symbol(&name);
    ctx.data.add_comm(symbol.clone(), 16);
    let address = abi::int_result_reg(ctx.emitter);
    for (word, slot) in [(0, first), (8, second)] {
        let offset = ctx.local_offset(slot)?;
        abi::emit_frame_slot_address(ctx.emitter, address, offset);
        abi::emit_store_reg_to_symbol(ctx.emitter, address, &symbol, word);
    }
    Ok(())
}

/// Withdraws main's published slots before its frame releases them.
pub(in crate::codegen) fn withdraw_main_global_bindings(ctx: &mut FunctionContext<'_>) {
    for name in ctx.module.data.global_names.clone() {
        let symbol = main_binding_symbol(&name);
        if ctx.data.has_comm(&symbol) {
            abi::emit_store_zero_to_symbol(ctx.emitter, &symbol, 0);
        }
    }
}

/// Removes a program global's binding, leaving the other members of its reference set alone.
///
/// The symbol is cleared before its owner is released, because that can run PHP code.
/// `pending_throw` collects a destructor's exception during eval writeback.
pub(super) fn unset_global_binding(
    ctx: &mut FunctionContext<'_>, name: &str, pending_throw: Option<usize>,
) {
    let result = abi::int_result_reg(ctx.emitter);
    let symbol = ir_global_symbol(name);
    super::globals_constants::emit_global_written_marker(ctx, name, 0);
    ctx.data.add_comm(symbol.clone(), 8);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, &symbol, 0);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_store_zero_to_symbol(ctx.emitter, &symbol, 0);
    if ctx.shared.global_has_reference(ctx.module, name) {
        rebind_main_to_global(ctx, name, pending_throw.map(|offset| offset + 16));
    }
    abi::emit_pop_reg(ctx.emitter, result);
    super::builtins::retire_eval_owner_with_entry(ctx.emitter, "__rt_decref_any", pending_throw);
}

/// Makes a program global share the borrowed persistent reference in the integer result.
///
/// Eval reports `$name = &$other` this way: the global joins another reference set.
pub(super) fn rebind_global_to_reference(
    ctx: &mut FunctionContext<'_>, name: &str, pending_throw: Option<usize>,
) {
    let result = abi::int_result_reg(ctx.emitter);
    let symbol = ir_global_symbol(name);
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, &symbol, 0);
    let wrapper = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_pop_reg(ctx.emitter, wrapper);
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_reg_move(ctx.emitter, result, wrapper);
    publish_box_as_global_cell(ctx, &symbol);
    super::globals_constants::emit_global_written_marker(ctx, name, 1);
    rebind_main_to_global(ctx, name, pending_throw.map(|offset| offset + 16));
    abi::emit_pop_reg(ctx.emitter, result);
    super::builtins::retire_eval_owner_with_entry(ctx.emitter, "__rt_decref_any", pending_throw);
}

/// Moves main's local to the global's current cell, creating the cell of an unassigned global.
///
/// Main's slots are updated before the lease on the previous cell is released.
fn rebind_main_to_global(ctx: &mut FunctionContext<'_>, name: &str, pending_throw: Option<usize>) {
    let result = abi::int_result_reg(ctx.emitter);
    let slot = abi::symbol_scratch_reg(ctx.emitter);
    let binding = main_binding_symbol(name);
    let done = ctx.next_label("global_main_binding_done");
    ctx.data.add_comm(binding.clone(), 16);
    abi::emit_load_symbol_to_reg(ctx.emitter, result, &binding, 0);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &done);
    materialize_global_ref_cell(ctx, &ir_global_symbol(name));
    abi::emit_call_label(ctx.emitter, "__rt_incref");
    let cell = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_reg_move(ctx.emitter, cell, result);
    abi::emit_load_symbol_to_reg(ctx.emitter, slot, &binding, 0);
    abi::emit_store_to_address(ctx.emitter, cell, slot, 0);
    abi::emit_load_symbol_to_reg(ctx.emitter, slot, &binding, 8);
    abi::emit_load_from_address(ctx.emitter, result, slot, 0);
    abi::emit_store_to_address(ctx.emitter, cell, slot, 0);
    super::builtins::retire_eval_owner_with_entry(ctx.emitter, "__rt_decref_any", pending_throw);
    ctx.emitter.label(&done);
}

/// Leaves the persistent reference shared by a referenced global in the integer result, or zero.
///
/// The box moves into the reference once; every alias of the cell then follows it.
pub(super) fn load_global_reference_wrapper(ctx: &mut FunctionContext<'_>, symbol: &str) {
    let result = abi::int_result_reg(ctx.emitter);
    let unassigned = ctx.next_label("global_wrapper_unassigned");
    abi::emit_load_symbol_to_reg(ctx.emitter, result, symbol, 0);
    abi::emit_branch_if_int_result_zero(ctx.emitter, &unassigned);
    abi::emit_call_label(ctx.emitter, "__rt_reference_cell_promote_mixed");
    abi::emit_load_from_address(ctx.emitter, result, result, 0);
    ctx.emitter.label(&unassigned);
}

/// Replaces the integer result with 1 when it differs from `value`, else 0.
pub(super) fn emit_result_is_not(emitter: &mut crate::codegen_support::emit::Emitter, value: u8) {
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- turn the tag comparison into a 0 or 1 result --
            emitter.instruction(&format!("cmp x0, #{value}"));                  // compare the loaded tag with the excluded one
            emitter.instruction("cset x0, ne");                                 // answer whether the tags differ
        }
        Arch::X86_64 => {
            // -- turn the tag comparison into a 0 or 1 result --
            emitter.instruction(&format!("cmp rax, {value}"));                  // compare the loaded tag with the excluded one
            emitter.instruction("setne al");                                    // answer whether the tags differ
            emitter.instruction("movzx eax, al");                               // clear the upper result bits
        }
    }
}
