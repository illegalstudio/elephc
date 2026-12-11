//! Purpose:
//! Lowers `preg_last_error()` / `preg_last_error_msg()` and the error-state bookkeeping
//! every `preg_*` call performs around its runtime helper.
//!
//! Called from:
//! - `crate::codegen::lower_inst::runtime_functions` for the two error builtins.
//! - `crate::codegen::lower_inst::builtins::regex` around each regex helper call.
//!
//! Key details:
//! - Each `preg_*` call clears `_preg_last_error` and `_preg_exec_error` first. The
//!   runtime's `__rt_preg_exec` wrapper records match failures (backtrack limit, malformed
//!   UTF-8) plus the outcome of its latest exec, which decides whether the call failed;
//!   the lowering records `PREG_INTERNAL_ERROR` when the helper reports an invalid
//!   pattern or the removed `/e` modifier.
//! - Like PHP, a call whose match failed returns `false` (`preg_match`, `preg_match_all`,
//!   `preg_split`) or `null` (`preg_replace`, `preg_replace_callback`) instead of the
//!   partial result the helper produced; that result is released.

use elephc_memoir::values::mixed_boxing;
use elephc_builtin_contract::pcre_errors::PREG_INTERNAL_ERROR;
use elephc_memoir::ValueTag;

use crate::codegen::abi;
use crate::codegen::platform::Arch;
use crate::codegen::Result;
use crate::ir::Instruction;

use super::super::super::context::FunctionContext;

const ERROR_SYMBOL: &str = "_preg_last_error";
const EXEC_ERROR_SYMBOL: &str = "_preg_exec_error";
/// Lowers `preg_last_error()` to a load of the runtime error slot.
pub(crate) fn lower_preg_last_error(ctx: &mut FunctionContext<'_>, inst: &Instruction) -> Result<()> {
    super::ensure_arg_count(inst, "preg_last_error", 0)?;
    abi::emit_load_symbol_to_reg(ctx.emitter, abi::int_result_reg(ctx.emitter), ERROR_SYMBOL, 0);
    super::store_if_result(ctx, inst)
}

/// Lowers `preg_last_error_msg()` through the runtime message table lookup.
pub(crate) fn lower_preg_last_error_msg(
    ctx: &mut FunctionContext<'_>,
    inst: &Instruction,
) -> Result<()> {
    super::ensure_arg_count(inst, "preg_last_error_msg", 0)?;
    abi::emit_call_label(ctx.emitter, "__rt_preg_last_error_msg");
    super::store_if_result(ctx, inst)
}

/// Clears the error slot and the last-exec outcome before a `preg_*` helper runs.
pub(super) fn emit_clear_error(ctx: &mut FunctionContext<'_>) {
    abi::emit_store_zero_to_symbol(ctx.emitter, ERROR_SYMBOL, 0);
    abi::emit_store_zero_to_symbol(ctx.emitter, EXEC_ERROR_SYMBOL, 0);
}

/// Branches to `label` when the helper's own last match failed, preserving the result registers.
///
/// This reads the last-exec outcome, not `_preg_last_error`: a nested `preg_*` call in a
/// `preg_replace_callback()` callback may record an error that PHP reports through
/// `preg_last_error()` without failing the outer call.
pub(super) fn emit_branch_if_error(ctx: &mut FunctionContext<'_>, label: &str) {
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", EXEC_ERROR_SYMBOL, 0);
            ctx.emitter.instruction(&format!("cbnz x10, {label}"));             // a recorded match error makes the call fail
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", EXEC_ERROR_SYMBOL, 0);
            ctx.emitter.instruction("test r10, r10");                           // did the helper record a match error?
            ctx.emitter.instruction(&format!("jnz {label}"));                   // a recorded match error makes the call fail
        }
    }
}

/// The count `preg_match()`/`preg_match_all()` carry once their own match failed, distinct
/// from the `-1` invalid-pattern sentinel.
pub(super) const MATCH_ERROR_COUNT: i64 = -2;

/// Turns the count in the result register into [`MATCH_ERROR_COUNT`] when the helper's own
/// match failed, keeping the `-1` invalid-pattern sentinel and the capture array register.
///
/// The outcome must be captured right after the helper returns: writing `$matches` next can
/// release its previous value and run a destructor whose nested `preg_*` call overwrites
/// `_preg_exec_error`, which would then fail (or pass) the outer call by someone else's result.
pub(super) fn emit_fold_exec_error_into_count(ctx: &mut FunctionContext<'_>) {
    let keep = ctx.next_label("preg_count_keep");
    let error_count = MATCH_ERROR_COUNT;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction("cmn x0, #1");                              // an invalid pattern keeps its -1 sentinel
            ctx.emitter.instruction(&format!("b.eq {keep}"));                   // leave the invalid-pattern result untouched
            abi::emit_load_symbol_to_reg(ctx.emitter, "x10", EXEC_ERROR_SYMBOL, 0);
            ctx.emitter.instruction(&format!("cbz x10, {keep}"));               // a clean match keeps its real count
            ctx.emitter.instruction(&format!("mov x0, #{error_count}"));        // remember this call's own match error in the count
        }
        Arch::X86_64 => {
            ctx.emitter.instruction("cmp rax, -1");                             // an invalid pattern keeps its -1 sentinel
            ctx.emitter.instruction(&format!("je {keep}"));                     // leave the invalid-pattern result untouched
            abi::emit_load_symbol_to_reg(ctx.emitter, "r10", EXEC_ERROR_SYMBOL, 0);
            ctx.emitter.instruction("test r10, r10");                           // did this call's own match record an error?
            ctx.emitter.instruction(&format!("jz {keep}"));                     // a clean match keeps its real count
            ctx.emitter.instruction(&format!("mov rax, {error_count}"));        // remember this call's own match error in the count
        }
    }
    ctx.emitter.label(&keep);
}

/// Pushes the current `preg_last_error()` code, preserving the result registers.
///
/// Paired with [`emit_pop_last_error`] around a `$matches` write: php-src empties `$matches`
/// before matching, so a destructor's nested `preg_*` error is overwritten by the outer call's
/// own outcome. Restoring the outer code after the write gives the same final state.
pub(super) fn emit_push_last_error(ctx: &mut FunctionContext<'_>) {
    let scratch = match ctx.emitter.target.arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    };
    abi::emit_load_symbol_to_reg(ctx.emitter, scratch, ERROR_SYMBOL, 0);
    abi::emit_push_reg(ctx.emitter, scratch);
}

/// Restores the `preg_last_error()` code saved by [`emit_push_last_error`], preserving the
/// result registers.
pub(super) fn emit_pop_last_error(ctx: &mut FunctionContext<'_>) {
    let scratch = match ctx.emitter.target.arch {
        Arch::AArch64 => "x10",
        Arch::X86_64 => "r10",
    };
    abi::emit_pop_reg(ctx.emitter, scratch);
    abi::emit_store_reg_to_symbol(ctx.emitter, scratch, ERROR_SYMBOL, 0);
}

/// Records `PREG_INTERNAL_ERROR`, preserving the result registers.
pub(super) fn emit_record_internal_error(ctx: &mut FunctionContext<'_>) {
    let internal = PREG_INTERNAL_ERROR;
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            ctx.emitter.instruction(&format!("mov x10, #{internal}"));          // an invalid pattern is PHP's internal error
            abi::emit_store_reg_to_symbol(ctx.emitter, "x10", ERROR_SYMBOL, 0);
        }
        Arch::X86_64 => {
            ctx.emitter.instruction(&format!("mov r10, {internal}"));           // an invalid pattern is PHP's internal error
            abi::emit_store_reg_to_symbol(ctx.emitter, "r10", ERROR_SYMBOL, 0);
        }
    }
}

/// Finishes a boxed `string|null` replacement result against the recorded error state.
///
/// A match error releases the helper's partial result and returns `null`; a `null`
/// result without one is an invalid pattern, recorded as `PREG_INTERNAL_ERROR`.
pub(super) fn finish_replacement_result(ctx: &mut FunctionContext<'_>) {
    let failed = ctx.next_label("preg_replace_match_error");
    let done = ctx.next_label("preg_replace_error_done");
    let keep = ctx.next_label("preg_replace_keep_result");
    let result = abi::int_result_reg(ctx.emitter);
    emit_branch_if_error(ctx, &failed);
    // -- a null result without a match error is an invalid pattern --
    abi::emit_push_reg(ctx.emitter, result);
    abi::emit_call_label(ctx.emitter, "__rt_mixed_unbox");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            elephc_memoir::emit_compare_value_tag(ctx.emitter, "x0", ValueTag::NULL); // did the helper return PHP null?
            ctx.emitter.instruction(&format!("b.ne {keep}"));                   // a string result needs no error record
        }
        Arch::X86_64 => {
            elephc_memoir::emit_compare_value_tag(ctx.emitter, "rax", ValueTag::NULL); // did the helper return PHP null?
            ctx.emitter.instruction(&format!("jne {keep}"));                    // a string result needs no error record
        }
    }
    emit_record_internal_error(ctx);
    ctx.emitter.label(&keep);
    abi::emit_pop_reg(ctx.emitter, result);
    abi::emit_jump(ctx.emitter, &done);
    // -- a match error replaces the partial result with null --
    ctx.emitter.label(&failed);
    abi::emit_call_label(ctx.emitter, "__rt_decref_mixed");
    match ctx.emitter.target.arch {
        Arch::AArch64 => {
            elephc_memoir::emit_load_value_tag(ctx.emitter, "x0", ValueTag::NULL); // fail with the canonical null tag
            ctx.emitter.instruction("mov x1, #0");                              // null has no low payload word
            ctx.emitter.instruction("mov x2, #0");                              // null has no high payload word
        }
        Arch::X86_64 => {
            elephc_memoir::emit_load_value_tag(ctx.emitter, "rax", ValueTag::NULL); // fail with the canonical null tag
            ctx.emitter.instruction("xor edi, edi");                            // null has no low payload word
            ctx.emitter.instruction("xor esi, esi");                            // null has no high payload word
        }
    }
    mixed_boxing::emit_prepared(ctx.emitter);
    ctx.emitter.label(&done);
}
