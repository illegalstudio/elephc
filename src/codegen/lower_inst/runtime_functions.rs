//! Purpose:
//! Routes typed EIR runtime-function IDs to bounded backend implementation groups.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_calls` for typed runtime operations.
//!
//! Key details:
//! - No PHP-name lookup participates in backend dispatch.
//! - Group files keep dispatch bounded while reusing the target-aware emitters.
//! - Builtins that reorder or remove elements rewind PHP's internal array pointer here,
//!   after their own lowering, so no runtime helper has to remember it.

use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{RuntimeFnId, Instruction};
use crate::types::PhpType;

mod group_00;
mod group_01;
mod group_02;
mod group_03;
mod group_04;
mod group_05;
mod group_06;
mod group_07;
mod group_08;
mod group_09;
mod group_10;
mod group_11;
mod group_12;
mod group_13;
mod group_14;
mod group_15;

/// Lowers one typed runtime function, then rewinds the internal pointer of every array
/// the function reordered.
pub(super) fn lower(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    dispatch(ctx, inst, target)?;
    let receivers = match target {
        // `array_multisort()` rewinds every array it is given; the sort flags are not arrays.
        RuntimeFnId::ArrayMultisort => inst.operands.len(),
        RuntimeFnId::ArrayPop | RuntimeFnId::ArrayShift | RuntimeFnId::ArrayUnshift
        | RuntimeFnId::ArraySplice | RuntimeFnId::Arsort | RuntimeFnId::Asort
        | RuntimeFnId::Krsort | RuntimeFnId::Ksort | RuntimeFnId::Natcasesort
        | RuntimeFnId::Natsort | RuntimeFnId::Rsort | RuntimeFnId::Shuffle
        | RuntimeFnId::Sort | RuntimeFnId::Uasort | RuntimeFnId::Uksort
        | RuntimeFnId::Usort => 1,
        _ => 0,
    };
    for index in 0..receivers {
        let operand = inst.operands[index];
        if matches!(
            ctx.value_php_type(operand)?.codegen_repr(),
            PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed
        ) {
            // -- sorts and stack operations rewind the internal pointer --
            let arg = abi::int_arg_reg_name(ctx.emitter.target, 0);
            ctx.load_value_to_reg(operand, arg)?;
            abi::emit_call_label(ctx.emitter, "__rt_array_cursor_rewind");
        }
    }
    Ok(())
}

/// Routes one typed runtime function to the dispatch group that implements it.
fn dispatch(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    target: RuntimeFnId,
) -> Result<()> {
    if let Some(result) = group_00::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_01::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_02::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_03::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_04::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_05::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_06::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_07::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_08::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_09::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_10::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_11::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_12::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_13::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_14::lower(ctx, inst, target) {
        return result;
    }
    if let Some(result) = group_15::lower(ctx, inst, target) {
        return result;
    }
    Err(CodegenIrError::invalid_module(format!(
        "missing backend dispatch for typed builtin target {}",
        target.as_eir(),
    )))
}
