//! Purpose:
//! Lowers the scope-reading and scope-writing array builtins `extract()` and `compact()`.
//!
//! Called from:
//! - The typed runtime-function dispatch groups for `RuntimeFnId::Extract` / `Compact`.
//!
//! Key details:
//! - Both builtins address the current frame's variables BY NAME, so they run against the
//!   materialized dynamic symbol table (the eval scope): locals are flushed before the call and,
//!   for `extract()`, reloaded after it. This mirrors the eval barrier machinery.
//! - `extract()` validates php-src's flag contract at the call site (catchable `ValueError` for
//!   an unknown low flag byte, a missing prefix for the prefixing modes, or a prefix that is not
//!   a valid identifier) and reports php-src's "Cannot re-assign $this" Error when the helper
//!   signals it with a negative count.
//! - `compact()` builds its result through `__rt_hash_new` / `__rt_compact_arg` because argument
//!   names may only be known at run time; literal-only calls never reach this lowering.
//! - The eval helpers own scratch offsets below `EVAL_STACK_BYTES`; this module reserves extra
//!   stack and keeps its own slots above that boundary so a scope reload cannot clobber them.
//! - `extract()` reloads through the eval access mask: `__rt_extract` marks every imported
//!   name's FNV bit in the caller's mask slot, so only imported names are written back and
//!   locals the call never touched keep their native storage (mirroring dynamic eval).

use crate::codegen::context::FunctionContext;
use crate::codegen::lower_inst::builtins::arrays::emit_mixed_array_argument_guard;
use crate::codegen::lower_inst::builtins::eval::{
    ensure_eval_scope, eval_sync_locals, flush_eval_scope_locals, load_eval_scope_to_arg,
    reload_dynamic_eval_scope_locals, EVAL_BRIDGE_STACK_BYTES, EVAL_SCOPE_ACCESS_MASK_OFFSET,
    EVAL_STACK_BYTES,
};
use crate::codegen::lower_inst::builtins::strings::load_value_as_string_to_regs;
use crate::codegen::lower_inst::exceptions::{emit_error, emit_value_error};
use crate::codegen::platform::Arch;
use crate::codegen::{abi, CodegenIrError, Result};
use crate::ir::{Instruction, ValueId};
use crate::types::PhpType;

use super::super::{expect_operand, resolve_int_operand_to_result, store_if_result};

/// Extra scratch bytes reserved beyond the eval helpers' own frame.
const EXTRA_STACK_BYTES: usize = 32;
/// Slot preserving the `extract()` import count / the `compact()` result hash across helpers.
const SAVED_WORD_OFFSET: usize = EVAL_STACK_BYTES;
/// Slots staging a `compact()` string argument's pointer and length across register setup.
const STAGED_PTR_OFFSET: usize = EVAL_STACK_BYTES + 8;
const STAGED_LEN_OFFSET: usize = EVAL_STACK_BYTES + 16;
/// Slot staging a boxed scalar argument's cell across the `__rt_compact_arg` call.
const BOXED_CELL_OFFSET: usize = EVAL_STACK_BYTES + 24;

/// EXTR_* low-byte values, matching php-src ext/standard/php_array.h.
const EXTR_SKIP: i64 = 1;
const EXTR_PREFIX_IF_EXISTS: i64 = 5;
const EXTR_IF_EXISTS: i64 = 6;

/// Lowers `extract($array, $flags = EXTR_OVERWRITE, $prefix = "")` through `__rt_extract`.
pub(crate) fn lower_extract(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    if inst.operands.is_empty() || inst.operands.len() > 3 {
        return Err(CodegenIrError::invalid_module(format!(
            "extract expected 1 to 3 args, got {}",
            inst.operands.len()
        )));
    }
    let array = expect_operand(inst, 0)?;
    let array_ty = ctx.value_php_type(array)?;
    match array_ty.codegen_repr() {
        PhpType::Array(_) | PhpType::AssocArray { .. } | PhpType::Mixed => {}
        other => {
            return Err(CodegenIrError::unsupported(format!(
                "extract for PHP type {:?}",
                other
            )))
        }
    }
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_BRIDGE_STACK_BYTES + EXTRA_STACK_BYTES);
    ensure_eval_scope(ctx)?;
    let sync_locals = eval_sync_locals(ctx);
    flush_eval_scope_locals(ctx, &sync_locals)?;
    // -- stage the flags and prefix in scratch slots; validation calls clobber arg registers --
    stage_extract_flags(ctx, inst)?;
    stage_extract_prefix(ctx, inst)?;
    emit_extract_flag_guards(ctx, inst)?;
    // -- load the call arguments last: scope, array, flags, prefix pointer/length --
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    ctx.load_value_to_reg(array, arg1)?;
    if array_ty.codegen_repr() == PhpType::Mixed {
        // PHP checks the `array` parameter at run time: a `mixed` holding no array is a TypeError.
        emit_mixed_array_argument_guard(ctx, "extract", "#1 ($array)", arg1)?;
    }
    // -- clear the reload access mask last: __rt_extract marks the names it imports --
    let mask_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_load_int_immediate(ctx.emitter, mask_reg, 0);
    abi::emit_store_to_sp(ctx.emitter, mask_reg, EVAL_SCOPE_ACCESS_MASK_OFFSET);
    let arg2 = abi::int_arg_reg_name(ctx.emitter.target, 2);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg2, SAVED_WORD_OFFSET);
    let arg3 = abi::int_arg_reg_name(ctx.emitter.target, 3);
    let arg4 = abi::int_arg_reg_name(ctx.emitter.target, 4);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg3, STAGED_PTR_OFFSET);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg4, STAGED_LEN_OFFSET);
    let arg5 = abi::int_arg_reg_name(ctx.emitter.target, 5);
    abi::emit_temporary_stack_address(ctx.emitter, arg5, EVAL_SCOPE_ACCESS_MASK_OFFSET);
    load_eval_scope_to_arg(ctx, 0);
    abi::emit_call_label(ctx.emitter, "__rt_extract");
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, result_reg, SAVED_WORD_OFFSET);
    reload_dynamic_eval_scope_locals(ctx, &sync_locals, None)?;
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, SAVED_WORD_OFFSET);
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_BRIDGE_STACK_BYTES + EXTRA_STACK_BYTES);
    // A negative count signals php-src's "Cannot re-assign $this" Error; the imports that
    // already happened stay in the scope and have been reloaded above, exactly like php-src.
    let ok = ctx.next_label("extract_count_ok");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("cmp {result_reg}, #0"));          // did the helper hit the $this guard?
            ctx.emitter.instruction(&format!("b.ge {ok}"));                     // a non-negative count imported cleanly
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("cmp {result_reg}, 0"));
            ctx.emitter.instruction(&format!("jge {ok}"));
        }
    }
    emit_error(ctx, "Cannot re-assign $this");
    ctx.emitter.label(&ok);
    store_if_result(ctx, inst)
}

/// Stages the `$flags` argument (default `EXTR_OVERWRITE`) into [`SAVED_WORD_OFFSET`].
fn stage_extract_flags(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let arg2 = abi::int_arg_reg_name(ctx.emitter.target, 2);
    match inst.operands.get(1) {
        Some(flags) => {
            resolve_int_operand_to_result(ctx, *flags, "extract flags")?;
            let result = abi::int_result_reg(ctx.emitter);
            match ctx.emitter.target.arch {
                Arch::AArch64 => ctx.emitter.instruction(&format!("mov {arg2}, {result}")),
                Arch::X86_64 => ctx.emitter.instruction(&format!("mov {arg2}, {result}")),
            };
        }
        None => abi::emit_load_int_immediate(ctx.emitter, arg2, 0),
    }
    abi::emit_store_to_sp(ctx.emitter, arg2, SAVED_WORD_OFFSET);
    Ok(())
}

/// Stages the `$prefix` argument (default `""`) into [`STAGED_PTR_OFFSET`]/[`STAGED_LEN_OFFSET`].
fn stage_extract_prefix(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    let scratch2 = abi::tertiary_scratch_reg(ctx.emitter);
    match inst.operands.get(2) {
        Some(prefix) => {
            load_value_as_string_to_regs(ctx, *prefix, "extract", scratch, scratch2)?;
        }
        None => {
            let (label, len) = ctx.data.add_string(b"");
            abi::emit_symbol_address(ctx.emitter, scratch, &label);
            abi::emit_load_int_immediate(ctx.emitter, scratch2, len as i64);
        }
    }
    abi::emit_store_to_sp(ctx.emitter, scratch, STAGED_PTR_OFFSET);
    abi::emit_store_to_sp(ctx.emitter, scratch2, STAGED_LEN_OFFSET);
    Ok(())
}

/// Validates php-src's `$flags` / `$prefix` contract around the staged argument set.
fn emit_extract_flag_guards(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    let scratch = abi::secondary_scratch_reg(ctx.emitter);
    abi::emit_load_temporary_stack_slot(ctx.emitter, scratch, SAVED_WORD_OFFSET);
    let flags_ok = ctx.next_label("extract_flags_ok");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("and {scratch}, {scratch}, #0xff")); // isolate the low extract-type byte
            ctx.emitter.instruction(&format!("cmp {scratch}, #{EXTR_IF_EXISTS}")); // types run 0..=EXTR_IF_EXISTS
            ctx.emitter.instruction(&format!("b.le {flags_ok}"));               // an in-range low byte proceeds
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("and {scratch}, 0xff"));
            ctx.emitter.instruction(&format!("cmp {scratch}, {EXTR_IF_EXISTS}"));
            ctx.emitter.instruction(&format!("jle {flags_ok}"));
        }
    }
    emit_value_error(ctx, "extract(): Argument #2 ($flags) must be a valid extract type");
    ctx.emitter.label(&flags_ok);
    // php-src requires the prefix argument for the prefixing modes (2..=5) when it was not passed.
    if inst.operands.len() < 3 {
        let no_prefix_needed = ctx.next_label("extract_prefix_not_required");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cmp {scratch}, #{EXTR_SKIP}")); // types above SKIP …
                ctx.emitter.instruction(&format!("b.le {no_prefix_needed}"));
                ctx.emitter.instruction(&format!("cmp {scratch}, #{EXTR_PREFIX_IF_EXISTS}")); // … up to PREFIX_IF_EXISTS …
                ctx.emitter.instruction(&format!("b.gt {no_prefix_needed}"));    // … need the prefix argument
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("cmp {scratch}, {EXTR_SKIP}"));
                ctx.emitter.instruction(&format!("jle {no_prefix_needed}"));
                ctx.emitter.instruction(&format!("cmp {scratch}, {EXTR_PREFIX_IF_EXISTS}"));
                ctx.emitter.instruction(&format!("jg {no_prefix_needed}"));
            }
        }
        emit_value_error(
            ctx,
            "extract(): Argument #3 ($prefix) is required when using this extract type",
        );
        ctx.emitter.label(&no_prefix_needed);
    }
    // A non-empty prefix must itself be a valid identifier.
    if inst.operands.get(2).is_some() {
        let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
        let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
        abi::emit_load_temporary_stack_slot(ctx.emitter, arg0, STAGED_PTR_OFFSET);
        abi::emit_load_temporary_stack_slot(ctx.emitter, arg1, STAGED_LEN_OFFSET);
        let prefix_ok = ctx.next_label("extract_prefix_ok");
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbz {arg1}, {prefix_ok}"));  // an empty prefix needs no check
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("test {arg1}, {arg1}"));
                ctx.emitter.instruction(&format!("je {prefix_ok}"));
            }
        }
        abi::emit_call_label(ctx.emitter, "__rt_valid_var_name");
        let result = abi::int_result_reg(ctx.emitter);
        match ctx.emitter.target.arch {
            Arch::AArch64 => {
                ctx.emitter.instruction(&format!("cbnz {result}, {prefix_ok}")); // a valid identifier proceeds
            }
            Arch::X86_64 => {
                ctx.emitter.instruction(&format!("test {result}, {result}"));
                ctx.emitter.instruction(&format!("jnz {prefix_ok}"));
            }
        }
        emit_value_error(ctx, "extract(): Argument #3 ($prefix) must be a valid identifier");
        ctx.emitter.label(&prefix_ok);
    }
    Ok(())
}

/// Lowers `compact(...$var_names)` through `__rt_hash_new` + per-argument `__rt_compact_arg`.
pub(crate) fn lower_compact(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    abi::emit_reserve_temporary_stack(ctx.emitter, EVAL_STACK_BYTES + EXTRA_STACK_BYTES);
    ensure_eval_scope(ctx)?;
    let sync_locals = eval_sync_locals(ctx);
    flush_eval_scope_locals(ctx, &sync_locals)?;
    // -- create the result hash (string keys, boxed Mixed values) --
    let arg0 = abi::int_arg_reg_name(ctx.emitter.target, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_int_immediate(ctx.emitter, arg0, inst.operands.len() as i64);
    abi::emit_load_int_immediate(ctx.emitter, arg1, 7);                         // entries hold boxed Mixed cells
    abi::emit_call_label(ctx.emitter, "__rt_hash_new");
    let result_reg = abi::int_result_reg(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, result_reg, SAVED_WORD_OFFSET);
    // -- feed each argument through the scope lookup --
    for (index, operand) in inst.operands.iter().enumerate() {
        emit_compact_arg(ctx, *operand, index + 1)?;
    }
    abi::emit_load_temporary_stack_slot(ctx.emitter, result_reg, SAVED_WORD_OFFSET);
    abi::emit_release_temporary_stack(ctx.emitter, EVAL_STACK_BYTES + EXTRA_STACK_BYTES);
    store_if_result(ctx, inst)
}

/// Loads one `compact()` argument and calls `__rt_compact_arg(scope, hash, tag, lo, hi, pos)`.
///
/// The tag is always a runtime Mixed tag: strings pass tag 1 with (ptr, len), packed arrays
/// tag 4 and hashes tag 5 with the container pointer, and every other argument is reduced to
/// its concrete triple through `__rt_extract_deref` so the helper sees the same tag php-src's
/// `zend_zval_value_name` would report. The helper returns the result hash because
/// `__rt_hash_set` may reallocate it, so the staged hash slot is updated after every call.
fn emit_compact_arg(ctx: &mut FunctionContext<'_>, operand: ValueId, position: usize) -> Result<()> {
    let ty = ctx.value_php_type(operand)?.codegen_repr();
    let arg2 = abi::int_arg_reg_name(ctx.emitter.target, 2);
    let arg3 = abi::int_arg_reg_name(ctx.emitter.target, 3);
    let arg4 = abi::int_arg_reg_name(ctx.emitter.target, 4);
    let mut boxed = false;
    match ty {
        PhpType::Str => {
            // A string argument is a variable name: stage the pointer/length pair, tag 1.
            let scratch = abi::secondary_scratch_reg(ctx.emitter);
            let scratch2 = abi::tertiary_scratch_reg(ctx.emitter);
            load_value_as_string_to_regs(ctx, operand, "compact", scratch, scratch2)?;
            abi::emit_store_to_sp(ctx.emitter, scratch, STAGED_PTR_OFFSET);
            abi::emit_store_to_sp(ctx.emitter, scratch2, STAGED_LEN_OFFSET);
            abi::emit_load_int_immediate(ctx.emitter, arg2, 1);                 // runtime tag 1 = string
            abi::emit_load_temporary_stack_slot(ctx.emitter, arg3, STAGED_PTR_OFFSET);
            abi::emit_load_temporary_stack_slot(ctx.emitter, arg4, STAGED_LEN_OFFSET);
        }
        PhpType::Array(_) => {
            // A packed array argument walks its element values: tag 4 + container pointer.
            ctx.load_value_to_reg(operand, arg3)?;
            abi::emit_load_int_immediate(ctx.emitter, arg2, 4);
            abi::emit_load_int_immediate(ctx.emitter, arg4, 0);
        }
        PhpType::AssocArray { .. } => {
            // A hash argument walks its entry values: tag 5 + container pointer.
            ctx.load_value_to_reg(operand, arg3)?;
            abi::emit_load_int_immediate(ctx.emitter, arg2, 5);
            abi::emit_load_int_immediate(ctx.emitter, arg4, 0);
        }
        PhpType::Mixed | PhpType::Union(_) => {
            // A boxed value reduces through `__rt_extract_deref` to its concrete triple.
            ctx.load_value_to_result(operand)?;
            emit_deref_current_cell(ctx)?;
            move_unboxed_to_compact_args(ctx, arg2, arg3, arg4);
        }
        _ => {
            // Any other static type boxes first so the runtime tag stays accurate (null,
            // tagged scalars, objects), then reduces exactly like a Mixed argument.
            let box_ty = ctx.mixed_box_type(operand)?;
            ctx.load_value_to_result(operand)?;
            crate::codegen::emit_box_current_value_as_mixed(ctx.emitter, &box_ty);
            let result = abi::int_result_reg(ctx.emitter);
            abi::emit_store_to_sp(ctx.emitter, result, BOXED_CELL_OFFSET);
            boxed = true;
            emit_deref_current_cell(ctx)?;
            move_unboxed_to_compact_args(ctx, arg2, arg3, arg4);
        }
    }
    // -- set the scope, result hash, and position arguments last (they survive no calls) --
    load_eval_scope_to_arg(ctx, 0);
    let arg1 = abi::int_arg_reg_name(ctx.emitter.target, 1);
    abi::emit_load_temporary_stack_slot(ctx.emitter, arg1, SAVED_WORD_OFFSET);
    let arg5 = abi::int_arg_reg_name(ctx.emitter.target, 5);
    abi::emit_load_int_immediate(ctx.emitter, arg5, position as i64);
    abi::emit_call_label(ctx.emitter, "__rt_compact_arg");
    // -- the helper returns the possibly reallocated hash; keep it for the next argument --
    let result = abi::int_result_reg(ctx.emitter);
    abi::emit_store_to_sp(ctx.emitter, result, SAVED_WORD_OFFSET);
    if boxed {
        // Release the temporary box; the helper only borrowed its payload during the call.
        abi::emit_load_temporary_stack_slot(ctx.emitter, result, BOXED_CELL_OFFSET);
        abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    }
    Ok(())
}

/// Reduces the current result-register cell to a concrete (tag, lo, hi) triple in place.
///
/// `__rt_extract_deref` takes (tag, lo, hi) with tag 7 marking a boxed cell and returns the
/// concrete triple in the same registers `__rt_mixed_unbox` uses, so both targets chain the
/// call without shuffling.
fn emit_deref_current_cell(ctx: &mut FunctionContext<'_>) -> Result<()> {
    let result = abi::int_result_reg(ctx.emitter);
    let (tag_reg, lo_reg, hi_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x0", "x1", "x2"),
        Arch::X86_64 => ("rax", "rdi", "rdx"),
    };
    debug_assert_eq!(result, tag_reg);
    ctx.emitter.instruction(&format!("mov {lo_reg}, {result}"));                 // pass the cell as the low word
    abi::emit_load_int_immediate(ctx.emitter, tag_reg, 7);                       // present it as a boxed Mixed payload
    abi::emit_load_int_immediate(ctx.emitter, hi_reg, 0);
    abi::emit_call_label(ctx.emitter, "__rt_extract_deref");
    Ok(())
}

/// Moves `__rt_mixed_unbox`'s (tag, lo, hi) result registers into the compact argument registers.
///
/// `__rt_mixed_unbox` returns tag/lo/hi in `x0`/`x1`/`x2` on AArch64 and `rax`/`rdi`/`rdx` on
/// x86_64; the destination argument registers overlap those outputs on both targets, so the high
/// word moves first.
fn move_unboxed_to_compact_args(ctx: &mut FunctionContext<'_>, tag: &str, lo: &str, hi: &str) {
    let (tag_reg, lo_reg, hi_reg) = match ctx.emitter.target.arch {
        Arch::AArch64 => ("x0", "x1", "x2"),
        Arch::X86_64 => ("rax", "rdi", "rdx"),
    };
    ctx.emitter.instruction(&format!("mov {hi}, {hi_reg}"));                     // save the high word before tag/lo overwrite it
    ctx.emitter.instruction(&format!("mov {lo}, {lo_reg}"));
    ctx.emitter.instruction(&format!("mov {tag}, {tag_reg}"));
}
