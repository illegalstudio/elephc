//! Purpose:
//! Invokes one cleanup callback while retaining any thrown exception for its owning cleanup frame.
//!
//! Called from:
//! - Deep object release, which must finish releasing siblings before propagating a destructor throw.
//!
//! Key details:
//! - The C arguments are a unary native entry, its payload, and an owned pending-Throwable slot.
//! - Both internal and C unary argument registers receive the payload on x86_64.
//! - The caller's handler and active exception are restored before ordinary cleanup resumes.
//! - The integer result reports a newly caught throw, independently of the pending owner slot.
//! - Validated scalar Mixed and empty typed-array releases keep the original dispatcher without a new handler.

use crate::cleanup_fast_paths::{empty_array, scalar_mixed};
use crate::layout::{TRY_HANDLER_DIAG_DEPTH_OFFSET, TRY_HANDLER_JMP_BUF_OFFSET, TRY_HANDLER_SLOT_SIZE};
use crate::{Arch, Emitter, ValueTag, abi};

const FRAME: usize = TRY_HANDLER_SLOT_SIZE + 64;
const HANDLER: usize = FRAME - 16;
const ENTRY: usize = 8;
const PAYLOAD: usize = 16;
const OUTPUT: usize = 24;
const PREVIOUS: usize = 32;
const CAUGHT: usize = 40;

/// Emits the non-escaping unary cleanup boundary; the caller owns the pending exception slot.
pub fn emit_cleanup_invoke(emitter: &mut impl Emitter, scalar_tags: &[ValueTag]) {
    let result = abi::int_result_reg(emitter);
    let arg0 = abi::int_arg_reg_name(emitter, 0);
    let older = match emitter.arch() { Arch::AArch64 => "x1", Arch::X86_64 => "rdi" };
    let scratch = abi::secondary_scratch_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_cleanup_invoke");
    crate::cleanup_fast_paths::program::emit_gate(emitter, "__rt_cleanup_invoke_program");
    let stack_pointer = match emitter.arch() { Arch::AArch64 => "sp", Arch::X86_64 => "rsp" };
    abi::emit_cmp_reg_to_symbol(emitter, stack_pointer, crate::stacks::STACK_LIMIT_SYMBOL);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("b.hs __rt_cleanup_invoke_stack_ok");           // still above the published stack floor
            emitter.instruction("b __rt_stack_overflow");                       // take the controlled fatal for non-deferred cleanup
            emitter.label("__rt_cleanup_invoke_stack_ok");
        }
        Arch::X86_64 => {
            emitter.instruction("jb __rt_stack_overflow");                      // take the controlled fatal for non-deferred cleanup
        }
    }
    scalar_mixed::emit_fast_path(emitter, scalar_tags);
    // -- save the callback and install a handler whose lifetime ends before returning --
    abi::emit_frame_prologue(emitter, FRAME);
    for (index, offset) in [ENTRY, PAYLOAD, OUTPUT].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter, index), offset);
    }
    crate::exception_state::ACTIVE_EXCEPTION.emit_load(emitter, result);
    abi::store_at_offset(emitter, result, PREVIOUS);
    crate::exception_state::ACTIVE_EXCEPTION.emit_clear(emitter);
    abi::emit_store_zero_to_local_slot(emitter, CAUGHT);
    crate::activation_records::emit_save_frame_try_prefix(emitter, result, HANDLER);
    abi::emit_frame_slot_address(emitter, result, HANDLER);
    crate::exception_state::HANDLER_CHAIN.emit_publish(emitter, result);
    abi::emit_frame_slot_address(emitter, arg0, HANDLER - TRY_HANDLER_JMP_BUF_OFFSET);
    emitter.save_exception_handler();                                           // retain cleanup control when the unary callback throws
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_cleanup_invoke_caught");
    abi::load_at_offset(emitter, result, PAYLOAD);
    if emitter.arch() == Arch::X86_64 {
        emitter.instruction("mov rdi, rax");                                    // support both internal and System V unary callback entries
    }
    abi::load_at_offset(emitter, scratch, ENTRY);
    abi::emit_call_reg(emitter, scratch);
    abi::emit_jump(emitter, "__rt_cleanup_invoke_return");

    // -- publish the newest exception before linking any older pending cleanup throw --
    emitter.label("__rt_cleanup_invoke_caught");
    abi::emit_load_int_immediate(emitter, result, 1);
    abi::store_at_offset(emitter, result, CAUGHT);
    crate::exception_state::ACTIVE_EXCEPTION.emit_load(emitter, result);
    crate::exception_state::ACTIVE_EXCEPTION.emit_clear(emitter);
    abi::load_at_offset(emitter, scratch, OUTPUT);
    abi::emit_load_from_address(emitter, older, scratch, 0);
    abi::emit_store_to_address(emitter, result, scratch, 0);
    abi::emit_call_label(emitter, "__rt_exception_chain");
    emitter.label("__rt_cleanup_invoke_return");
    for (symbol, offset) in [
        (crate::exception_state::HANDLER_CHAIN.symbol(), HANDLER),
        ("_rt_diag_suppression", HANDLER - TRY_HANDLER_DIAG_DEPTH_OFFSET),
        (crate::exception_state::ACTIVE_EXCEPTION.symbol(), PREVIOUS),
    ] {
        abi::load_at_offset(emitter, result, offset);
        abi::emit_store_reg_to_symbol(emitter, result, symbol, 0);
    }
    abi::load_at_offset(emitter, result, CAUGHT);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
    empty_array::emit_candidate(emitter, scalar_mixed::PROTECTED, scalar_mixed::DIRECT);
    crate::cleanup_fast_paths::program::emit_direct_entry(emitter);
}

/// Passes one unary cleanup through the bounded helper, accumulating throws in a caller frame slot.
pub fn emit_guarded_cleanup_call(
    emitter: &mut impl Emitter,
    entry: &str,
    payload: &str,
    pending_offset: usize,
) {
    let arg0 = abi::int_arg_reg_name(emitter, 0);
    let arg1 = abi::int_arg_reg_name(emitter, 1);
    let arg2 = abi::int_arg_reg_name(emitter, 2);
    abi::emit_reg_move(emitter, arg1, payload);
    abi::emit_symbol_address(emitter, arg0, entry);
    abi::emit_frame_slot_address(emitter, arg2, pending_offset);
    abi::emit_call_label(emitter, "__rt_cleanup_invoke");
}
