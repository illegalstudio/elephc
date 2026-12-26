//! Purpose:
//! Lowers `Op::MixedMinMax`, PHP's variadic `min()` / `max()` over operands that are not all
//! statically `int` or all statically `float`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::lower_instruction()`.
//!
//! Key details:
//! - A two-argument selection with a proven frame cell is emitted inline by
//!   `stack_cell::lower_min_max`: the frame proof guarantees both operands hold an integer
//!   or a float.
//! - Every other selection calls `__rt_mixed_min_max_select`, which follows php-src's
//!   comparison modes across all operands and returns the winning operand's borrowed cell.
//!   A result with a frame cell copies that cell's tag and payload; any other result is an
//!   owned `__rt_mixed_clone` of it. The winner is never retained in place of a copy: a
//!   write through a reference to the operand's variable changes that cell.
//! - A runtime-typed selection whose result is only read (`guarded_cell_offsets`)
//!   copies a numeric winner into its own frame cell and allocates nothing; only a
//!   non-numeric winner takes the owned heap path.
//! - Operands are only read. A boxed operand is passed as its cell pointer; a raw integer,
//!   float or bool is written to a temporary stack cell with the Mixed tag/payload layout, so
//!   lending it to the helper allocates nothing.
//! - An object beside a string runs a user `__toString()`, which may throw or replace the
//!   variable a box came from. Boxed operands are then retained and registered for exceptional
//!   cleanup until the winner has been copied.

use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::platform::Arch;
use crate::codegen::{CodegenIrError, Result};
use crate::codegen_support::try_handlers::EXCEPTION_GUARD_SLOT_SIZE;
use crate::ir::{may_reach_object_string_comparison, Immediate, Instruction, MinMaxRule, ValueId};
use crate::types::PhpType;

use super::super::callable_guards;
use super::{stack_cell, store_if_result};

/// Bytes of the helper's pointer-array entry for one operand.
const POINTER_BYTES: usize = 8;
/// Bytes of the temporary Mixed-shaped cell reserved for one raw scalar operand.
const CELL_BYTES: usize = 24;
/// Bytes that saving the result register adds below the staging area.
const PUSHED_BYTES: usize = 16;

/// Lowers one `min()`/`max()` selection into a frame cell or an owned heap cell.
pub(in crate::codegen::lower_inst) fn lower_mixed_min_max(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    let rule = expect_rule(inst)?;
    let cell = inst.result.and_then(|value| ctx.numeric_cell_offsets.get(&value).copied());
    if let (true, Some(offset)) = (rule.is_pair(), cell) {
        return stack_cell::lower_min_max(ctx, inst, offset, rule);
    }
    // Staging area: the pointer array the helper walks, then one temporary cell per operand.
    let count = inst.operands.len();
    let runs_callback = cell.is_none() && may_run_string_conversion(ctx, inst)?;
    let cells_base = count * POINTER_BYTES;
    let guards_base = (cells_base + count * CELL_BYTES + 15) & !15;
    let staging = guards_base + if runs_callback { count * EXCEPTION_GUARD_SLOT_SIZE } else { 0 };
    let mut retained = Vec::new();
    abi::emit_reserve_temporary_stack(ctx.emitter, staging);
    for (index, &operand) in inst.operands.iter().enumerate() {
        let pointer_slot = index * POINTER_BYTES;
        let boxed = stage_operand(ctx, operand, pointer_slot, cells_base + index * CELL_BYTES)?;
        if runs_callback && boxed {
            let record = guards_base + index * EXCEPTION_GUARD_SLOT_SIZE;
            let result = abi::int_result_reg(ctx.emitter);
            abi::emit_load_temporary_stack_slot(ctx.emitter, result, pointer_slot);
            abi::emit_incref_if_refcounted(ctx.emitter, &PhpType::Mixed);
            callable_guards::guard_saved_owner(ctx.emitter, record, pointer_slot);
            retained.push((pointer_slot, record));
        }
    }
    let (cells, count_reg, rule_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x0", "x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi", "rdx"),
    };
    abi::emit_temporary_stack_address(ctx.emitter, cells, 0);
    abi::emit_load_int_immediate(ctx.emitter, count_reg, count as i64);
    abi::emit_load_int_immediate(ctx.emitter, rule_reg, rule.immediate());
    // -- select, detach the winner and release the operands --
    abi::emit_call_label(ctx.emitter, "__rt_mixed_min_max_select");
    if runs_callback {
        // An owned heap copy is valid for every consumer, including one that reads a guarded cell.
        abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
        release_retained(ctx, &retained);
        abi::emit_release_temporary_stack(ctx.emitter, staging);
        return store_if_result(ctx, inst);
    }
    if let Some(offset) = cell {
        // The winner may be a temporary cell, so it is read before the staging area goes.
        return stack_cell::store_selected(ctx, inst, offset, staging);
    }
    if let Some(offset) = inst.result.and_then(|value| ctx.guarded_cell_offsets.get(&value).copied()) {
        return stack_cell::store_guarded(ctx, inst, offset, staging);
    }
    // The selected cell pointer is already in the clone helper's argument register.
    abi::emit_call_label(ctx.emitter, "__rt_mixed_clone");
    abi::emit_release_temporary_stack(ctx.emitter, staging);
    store_if_result(ctx, inst)
}

/// Returns whether one comparison of the selection may run a user `__toString()`.
fn may_run_string_conversion(ctx: &FunctionContext<'_>, inst: &Instruction) -> Result<bool> {
    if !ctx.module.compares_through_user_string_conversion() {
        return Ok(false);
    }
    let types = inst
        .operands
        .iter()
        .map(|&operand| ctx.value_php_type(operand))
        .collect::<Result<Vec<_>>>()?;
    Ok(types.iter().enumerate().any(|(index, left)| {
        types[index + 1..].iter().any(|right| may_reach_object_string_comparison(left, right))
    }))
}

/// Ends the exceptional ownership of the retained operand boxes and releases them, keeping the
/// boxed result. Each entry holds the operand's pointer slot and its guard record.
fn release_retained(ctx: &mut FunctionContext<'_>, retained: &[(usize, usize)]) {
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_push_reg(ctx.emitter, result);
    // -- release each retained operand, keeping the result --
    for &(pointer_slot, record) in retained {
        callable_guards::unguard_saved_owner(ctx.emitter, PUSHED_BYTES + record);
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, PUSHED_BYTES + pointer_slot);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    }
    abi::emit_pop_reg(ctx.emitter, result);
}

/// Stores the pointer to one operand's Mixed-shaped cell in its pointer-array entry, and returns
/// whether that cell is the operand's own box.
///
/// A boxed operand already is such a cell. A raw scalar gets the temporary cell at
/// `cell_base` (`[tag][payload][0]`), which stays valid until the staging area is released.
fn stage_operand(
    ctx: &mut FunctionContext<'_>,
    value: ValueId,
    pointer_slot: usize,
    cell_base: usize,
) -> Result<bool> {
    let result = abi::int_result_reg(ctx.emitter);
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    let tag = match ctx.load_value_to_result(value)?.codegen_repr() {
        PhpType::Mixed | PhpType::Union(_) => None,
        PhpType::Int => Some(0),
        // Lowering boxes a bool operand; a raw one is still lent as a bool-tagged cell.
        PhpType::Bool | PhpType::False => Some(3),
        PhpType::Float => {
            abi::emit_reg_move(ctx.emitter, result, abi::float_result_reg(ctx.emitter));
            Some(2)
        }
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "mixed_min_max operand of PHP type {:?}",
                other
            )))
        }
    };
    if let Some(tag) = tag {
        // -- lend the raw scalar to the helper as a temporary Mixed-shaped stack cell --
        abi::emit_temporary_stack_address(ctx.emitter, scratch, cell_base);
        abi::emit_store_to_address(ctx.emitter, result, scratch, 8);
        abi::emit_load_int_immediate(ctx.emitter, result, tag);
        abi::emit_store_to_address(ctx.emitter, result, scratch, 0);
        abi::emit_load_int_immediate(ctx.emitter, result, 0);
        abi::emit_store_to_address(ctx.emitter, result, scratch, 16);
        abi::emit_reg_move(ctx.emitter, result, scratch);
    }
    abi::emit_temporary_stack_address(ctx.emitter, scratch, pointer_slot);
    abi::emit_store_to_address(ctx.emitter, result, scratch, 0);
    Ok(tag.is_none())
}

/// Returns the selection rule attached to the EIR instruction.
fn expect_rule(inst: &Instruction) -> Result<MinMaxRule> {
    match inst.immediate {
        Some(Immediate::I64(rule)) => MinMaxRule::from_immediate(rule),
        _ => None,
    }
    .ok_or_else(|| {
        CodegenIrError::invalid_module(format!("{} missing min/max rule immediate", inst.op.name()))
    })
}
