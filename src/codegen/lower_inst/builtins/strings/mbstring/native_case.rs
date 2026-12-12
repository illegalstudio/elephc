//! Purpose:
//! Lowers UTF-8 case mapping (`mb_strtolower()`, `mb_strtoupper()`, `mb_convert_case()`,
//! `mb_stripos()`, `mb_strripos()`) to the native case helpers in programs that leave the
//! mbstring bridge out.
//!
//! Called from:
//! - `super::lower_mbstring()` and `super::lower_mb_position_int()` before any bridge path.
//!
//! Key details:
//! - `crate::ir::native_mbstring::case_call` proves the operand shape, with the same rule
//!   runtime-feature discovery used to leave the bridge out; the module's runtime features
//!   say whether this program got the helpers.
//! - Nothing falls back to the bridge here: `__rt_mb_case_utf8` substitutes `?` for invalid
//!   input, which is PHP's default and cannot have been changed without the bridge.
//! - The helpers take C arguments, so operands move from the string result registers into
//!   the argument registers in an order that never overwrites a pending source.

use super::*;
use crate::ir::native_mbstring::NativeCaseCall;

/// The substitute character PHP writes for invalid input until a program changes it.
const SUBSTITUTE: i64 = b'?' as i64;

/// Returns how the native helpers answer this call in a program without the bridge.
fn native_call(ctx: &FunctionContext<'_>, inst: &Instruction) -> Option<NativeCaseCall> {
    let features = ctx.module.required_runtime_features;
    if !features.mb_case || features.mbstring || features.eval_bridge {
        return None;
    }
    crate::ir::native_mbstring::case_call(ctx.module, ctx.function, inst)
}

/// Lowers a native case call and stores its PHP result; returns false for any other call.
pub(super) fn try_lower(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<bool> {
    match native_call(ctx, inst) {
        Some(NativeCaseCall::Convert { mode }) => lower_convert(ctx, inst, mode)?,
        Some(NativeCaseCall::Position { reverse }) => {
            let name = lower_position(ctx, inst, reverse)?;
            super::super::search::box_search_result(ctx, name);
        }
        None => return Ok(false),
    }
    store_if_result(ctx, inst)?;
    Ok(true)
}

/// Lowers a native position call whose result the cast sink reads as a raw integer, where
/// PHP's `(int) false` is zero; returns false for any other call.
pub(super) fn try_lower_position_int(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<bool> {
    let Some(NativeCaseCall::Position { reverse }) = native_call(ctx, inst) else {
        return Ok(false);
    };
    lower_position(ctx, inst, reverse)?;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmp x0, #0");                              // did the search report that the needle is missing?
            ctx.emitter.instruction("csel x0, xzr, x0, lt");                    // a missing needle is false, and (int) false is zero
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("xor r10d, r10d");                          // the zero a missing needle becomes
            ctx.emitter.instruction("test rax, rax");                           // did the search report that the needle is missing?
            ctx.emitter.instruction("cmovs rax, r10");                          // a missing needle is false, and (int) false is zero
        }
    }
    store_if_result(ctx, inst)?;
    Ok(true)
}

/// Converts the subject with `__rt_mb_case_utf8` and leaves the owned result in the string
/// result registers.
fn lower_convert(ctx: &mut FunctionContext<'_>, inst: &Instruction, mode: i64) -> Result<()> {
    let name = "mb_convert_case";
    let target = ctx.emitter.target;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_reserve_temporary_stack(ctx.emitter, 16);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 0), pointer);
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 1), length);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 2), mode);
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 3), SUBSTITUTE);
    abi::emit_temporary_stack_address(ctx.emitter, abi::int_arg_reg_name(target, 4), 0);
    abi::emit_call_label(ctx.emitter, "__rt_mb_case_utf8");
    abi::emit_reg_move(ctx.emitter, pointer, result);
    abi::emit_load_temporary_stack_slot(ctx.emitter, length, 0);
    abi::emit_release_temporary_stack(ctx.emitter, 16);
    Ok(())
}

/// Searches with `__rt_mb_stripos_utf8` and leaves the character position, or a negative
/// value for a missing needle, in the integer result register. An offset outside the
/// haystack throws PHP's `ValueError`. Returns the PHP function name.
fn lower_position(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
    reverse: bool,
) -> Result<&'static str> {
    let name = if reverse { "mb_strripos" } else { "mb_stripos" };
    let target = ctx.emitter.target;
    let (pointer, length) = abi::string_result_regs(ctx.emitter);
    let result = abi::int_result_reg(ctx.emitter);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 0)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    load_value_as_string_to_regs(ctx, expect_operand(inst, 1)?, name, pointer, length)?;
    abi::emit_push_reg_pair(ctx.emitter, pointer, length);
    match inst.operands.get(2).copied() {
        Some(offset) => load_as_int(ctx, offset, name)?,
        None => abi::emit_load_int_immediate(ctx.emitter, result, 0),
    }
    abi::emit_reg_move(ctx.emitter, abi::int_arg_reg_name(target, 4), result);
    abi::emit_pop_reg_pair(
        ctx.emitter,
        abi::int_arg_reg_name(target, 2),
        abi::int_arg_reg_name(target, 3),
    );
    abi::emit_pop_reg_pair(
        ctx.emitter,
        abi::int_arg_reg_name(target, 0),
        abi::int_arg_reg_name(target, 1),
    );
    abi::emit_load_int_immediate(ctx.emitter, abi::int_arg_reg_name(target, 5), i64::from(reverse));
    abi::emit_call_label(ctx.emitter, "__rt_mb_stripos_utf8");
    let contained = ctx.next_label("mb_stripos_offset_ok");
    let bad_offset = crate::codegen_support::runtime::MB_STRIPOS_BAD_OFFSET;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmn x0, #{}", -bad_offset));      // did the helper reject the offset?
            ctx.emitter.instruction(&format!("b.ne {contained}"));              // any other answer is a search result
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp rax, {bad_offset}"));         // did the helper reject the offset?
            ctx.emitter.instruction(&format!("jne {contained}"));               // any other answer is a search result
        }
    }
    super::super::super::exceptions::emit_value_error(
        ctx,
        &format!("{name}(): Argument #3 ($offset) must be contained in argument #1 ($haystack)"),
    );
    ctx.emitter.label(&contained);
    Ok(name)
}
