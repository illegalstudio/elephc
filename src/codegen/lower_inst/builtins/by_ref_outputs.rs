//! Purpose:
//! Shared write-back of a builtin's by-reference output parameter (`flock()`'s `$would_block`,
//! `fsockopen()`'s `$error_code`/`$error_message`, `stream_socket_accept()`'s `$peer_name`,
//! `headers_sent()`'s `$filename`/`$line`, ...) into the PHP variable the caller named.
//!
//! Called from:
//! - The stream and output-buffering builtin lowerers that return a value AND fill an output.
//!
//! Key details:
//! - An output operand is the load of the variable the call names. Two loads can name it: a plain
//!   `load_local`, and a `load_ref_cell` once the variable is a reference (a by-reference
//!   parameter, a `global`, a `static`, a closure's `use (&$x)`, or a local another by-reference
//!   argument promoted). Honouring only the first made the backend refuse every call whose
//!   output variable the lowering had promoted to a reference cell -- notably a variable first
//!   written by the call itself (`flock($h, LOCK_EX | LOCK_NB, $wouldBlock)`), which the
//!   by-reference binding promotes before the call.
//! - The store itself goes through `publish_current_owned_output`, which owns the slot's
//!   representation (raw, reference cell, or decided at run time) and retires the previous
//!   payload. Writing the frame offset directly, as the per-builtin stores used to, skipped a
//!   reference cell entirely and leaked the previous box of a gradual variable.
//! - The helpers keep the caller's result register and every register it lists live across the
//!   store, because publishing boxes, copies and releases through runtime calls.

use crate::codegen::abi;
use crate::codegen::context::FunctionContext;
use crate::codegen::{CodegenIrError, Result};
use crate::ir::{Immediate, LocalSlotId, Op, ValueDef, ValueId};
use crate::types::PhpType;

/// Resolves the variable slot a by-reference output operand names, when it names one.
///
/// Returns `Ok(None)` for an operand that is not the load of a variable (a property, an element,
/// an expression): those places are written back by the call-site rewrite in the IR lowering, not
/// here.
pub(crate) fn output_local_slot(
    ctx: &FunctionContext<'_>,
    value: ValueId,
) -> Result<Option<LocalSlotId>> {
    let Some(value_ref) = ctx.function.value(value) else {
        return Err(CodegenIrError::missing_entry("value", value.as_raw()));
    };
    let ValueDef::Instruction { inst, .. } = value_ref.def else {
        return Ok(None);
    };
    let Some(inst_ref) = ctx.function.instruction(inst) else {
        return Err(CodegenIrError::missing_entry("instruction", inst.as_raw()));
    };
    if matches!(inst_ref.op, Op::LoadLocal | Op::LoadRefCell) {
        if let Some(Immediate::LocalSlot(slot)) = inst_ref.immediate {
            return Ok(Some(slot));
        }
    }
    Ok(None)
}

/// Pushes the registers a store must keep live, in order, skipping the zero register.
fn push_preserved(ctx: &mut FunctionContext<'_>, preserve: &[&str]) -> Vec<String> {
    let mut pushed: Vec<String> = Vec::new();
    for reg in preserve {
        if *reg == "xzr" || pushed.iter().any(|seen| seen == reg) {
            continue;
        }
        abi::emit_push_reg(ctx.emitter, reg);
        pushed.push((*reg).to_string());
    }
    pushed
}

/// Pops the registers [`push_preserved`] saved, in reverse order.
fn pop_preserved(ctx: &mut FunctionContext<'_>, pushed: &[String]) {
    for reg in pushed.iter().rev() {
        abi::emit_pop_reg(ctx.emitter, reg);
    }
}

/// Loads `reg` (or zero for the AArch64 zero register) into `dest`.
fn move_or_zero(ctx: &mut FunctionContext<'_>, dest: &str, reg: &str) {
    if reg == "xzr" {
        abi::emit_load_int_immediate(ctx.emitter, dest, 0);
    } else if reg != dest {
        abi::emit_reg_move(ctx.emitter, dest, reg);
    }
}

/// Writes an integer held in `value_reg` into the output variable `slot`.
///
/// The variable may be `Int`, `Bool`, a tagged scalar, or gradual (`Mixed`, which receives a
/// boxed int). `preserve` lists the registers the caller still needs afterwards; the result
/// register is always preserved.
pub(crate) fn store_int_output(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    value_reg: &str,
    preserve: &[&str],
) -> Result<()> {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let storage = ctx.local_php_type(slot)?.codegen_repr();
    if !matches!(
        storage,
        PhpType::Int | PhpType::Bool | PhpType::TaggedScalar | PhpType::Mixed
    ) {
        return Err(CodegenIrError::unsupported(format!(
            "by-reference integer output into a variable with PHP type {:?}",
            storage
        )));
    }
    let mut keep: Vec<&str> = vec![result_reg, value_reg];
    keep.extend_from_slice(preserve);
    let pushed = push_preserved(ctx, &keep);
    move_or_zero(ctx, result_reg, value_reg);
    match storage {
        PhpType::Mixed => {
            crate::codegen::emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Int);
        }
        PhpType::TaggedScalar => {
            crate::codegen::sentinels::emit_tagged_scalar_from_int_result(ctx.emitter);
        }
        _ => {}
    }
    let produced = match storage {
        PhpType::Mixed => PhpType::Int,
        other => other,
    };
    super::super::local_stores::publish_current_owned_output(ctx, slot, &produced)?;
    pop_preserved(ctx, &pushed);
    Ok(())
}

/// Writes the string at (`ptr_reg`, `len_reg`) into the output variable `slot`.
///
/// The bytes are copied to a fresh owned string first, because the sources are literals or
/// runtime-held buffers the variable must not alias. The variable may be `Str` or gradual
/// (`Mixed`, which receives a boxed string). `preserve` lists the registers the caller still
/// needs afterwards; the result register is always preserved.
pub(crate) fn store_string_output(
    ctx: &mut FunctionContext<'_>,
    slot: LocalSlotId,
    ptr_reg: &str,
    len_reg: &str,
    preserve: &[&str],
) -> Result<()> {
    let result_reg = abi::int_result_reg(ctx.emitter);
    let storage = ctx.local_php_type(slot)?.codegen_repr();
    if !matches!(storage, PhpType::Str | PhpType::Mixed) {
        return Err(CodegenIrError::unsupported(format!(
            "by-reference string output into a variable with PHP type {:?}",
            storage
        )));
    }
    let (str_ptr, str_len) = abi::string_result_regs(ctx.emitter);
    let mut keep: Vec<&str> = vec![result_reg, str_ptr, str_len, ptr_reg, len_reg];
    keep.extend_from_slice(preserve);
    let pushed = push_preserved(ctx, &keep);
    // Order the two moves so a source sitting in the other destination is read first.
    if len_reg == str_ptr {
        move_or_zero(ctx, str_len, len_reg);
        move_or_zero(ctx, str_ptr, ptr_reg);
    } else {
        move_or_zero(ctx, str_ptr, ptr_reg);
        move_or_zero(ctx, str_len, len_reg);
    }
    abi::emit_call_label(ctx.emitter, "__rt_str_persist");
    if storage == PhpType::Mixed {
        crate::codegen::emit_box_current_owned_value_as_mixed(ctx.emitter, &PhpType::Str);
    }
    super::super::local_stores::publish_current_owned_output(ctx, slot, &PhpType::Str)?;
    pop_preserved(ctx, &pushed);
    Ok(())
}
