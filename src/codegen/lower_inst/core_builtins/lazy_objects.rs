//! Purpose:
//! Lowers the lazy-object operations to the helpers of
//! `crate::codegen_support::runtime::objects::lazy`.
//!
//! Called from:
//! - `crate::codegen::lower_inst::core_builtins::lower_core_builtin()`.
//!
//! Key details:
//! - Every operand is pushed before any argument register is written, because loading one may use
//!   the register another was put in.
//! - A receiver keeps its representation: a raw object pointer resolves to one, a boxed value to
//!   the address of a cell.

use crate::codegen::{abi, Result};
use crate::ir::Instruction;
use crate::types::PhpType;

use super::super::super::context::FunctionContext;

/// Loads integer-width operands into the first argument registers and calls a helper.
fn call_with_words(ctx: &mut FunctionContext<'_>, inst: &Instruction, helper: &str) -> Result<()> {
    let target = ctx.emitter.target;
    for index in 0..3 {
        ctx.load_value_to_result(super::expect_operand(inst, index)?)?;
        abi::emit_push_reg(ctx.emitter, abi::int_result_reg(ctx.emitter));
    }
    for index in (0..3).rev() {
        abi::emit_pop_reg(ctx.emitter, abi::int_arg_reg_name(target, index));
    }
    abi::emit_call_label(ctx.emitter, helper);
    Ok(())
}

/// Lowers a change to or a read of one part of an object's lazy state.
pub(super) fn lower_lazy_part(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    call_with_words(ctx, inst, "__rt_lazy_part")
}

/// Lowers the move of one raw word.
pub(super) fn lower_lazy_word(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    call_with_words(ctx, inst, "__rt_lazy_word")
}

/// Returns whether a receiver is held as a boxed value.
fn is_boxed(ty: &PhpType) -> bool {
    matches!(ty.codegen_repr(), PhpType::Mixed | PhpType::Union(_))
}

/// Lowers the choice of the object a property access addresses.
pub(super) fn lower_lazy_resolve(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let target = ctx.emitter.target;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    for index in [2, 1] {
        ctx.load_value_to_result(super::expect_operand(inst, index)?)?;
        abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    }
    let receiver = ctx.load_value_to_result(super::expect_operand(inst, 0)?)?;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), abi::int_result_reg(ctx.emitter));
    for index in [1, 3] {
        let pointer = abi::int_arg_reg_name(target, index);
        let length = abi::int_arg_reg_name(target, index + 1);
        abi::emit_pop_reg_pair(ctx.emitter, pointer, length);
    }
    let helper = if is_boxed(&receiver) { "__rt_lazy_resolve_mixed" } else { "__rt_lazy_resolve" };
    abi::emit_call_label(ctx.emitter, helper);
    Ok(())
}

/// Lowers the choice of the object a walk of all properties reads.
pub(super) fn lower_lazy_force(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let target = ctx.emitter.target;
    let receiver = ctx.load_value_to_result(super::expect_operand(inst, 0)?)?;
    if !is_boxed(&receiver) {
        abi::emit_call_label(ctx.emitter, "__rt_lazy_force");
        return Ok(());
    }
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), abi::int_result_reg(ctx.emitter));
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 1), "_lazy_state_key");
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), 0);
    abi::emit_symbol_address(ctx.emitter, abi::int_arg_reg_name(target, 3), "_lazy_walk_tags");
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 4), 1);
    abi::emit_call_label(ctx.emitter, "__rt_lazy_resolve_mixed");
    Ok(())
}
