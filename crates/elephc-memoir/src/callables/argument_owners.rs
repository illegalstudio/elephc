//! Purpose:
//! Emits acquisition, visitation and draining of private descriptor-owner lists.
//!
//! Called from:
//! - Compiler adapters for native eval calls.
//!
//! Key details:
//! - The two-word nodes detach before release, and visitation exposes each real owner slot to GC.
//! - Native eval bridges publish the owner-list head before casting an argument.

use crate::{
    Arch, Emitter, abi, exception_state, layout::TRY_HANDLER_SLOT_SIZE,
    owner_records::{self, Context},
};

/// Enumerates descriptor ownership as saved Fiber edges instead of treating raw nodes as roots.
pub fn emit_visitor(emitter: &mut impl Emitter, entry: &str, visit_slot: &str) {
    let result = abi::int_result_reg(emitter);
    let next = abi::secondary_scratch_reg(emitter);
    let again = &format!("{entry}_next");
    let done = &format!("{entry}_done");
    emitter.label_global(entry);
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter, 1), 16);
    abi::emit_load_from_address(emitter, result, abi::int_arg_reg_name(emitter, 0), 0);
    abi::store_at_offset(emitter, result, 8);
    emitter.label(again);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_branch_if_int_result_zero(emitter, done);
    abi::emit_load_from_address(emitter, next, result, 0);
    abi::store_at_offset(emitter, next, 8);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction("add x0, x0, #8"),                 // expose the node's actual descriptor owner slot
        Arch::X86_64 => emitter.instruction("lea rdi, [rax + 8]"),              // pass the descriptor slot rather than the raw node allocation
    }
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter, 1), 0);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter, 2), 16);
    abi::emit_call_label(emitter, visit_slot);
    abi::emit_jump(emitter, again);
    emitter.label(done);
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Adopts a managed descriptor in a private native node, returning the same borrowed descriptor.
pub fn emit_keep(emitter: &mut impl Emitter, entry: &str, is_managed: &str) {
    let result = abi::int_result_reg(emitter);
    let node = abi::secondary_scratch_reg(emitter);
    let head = abi::tertiary_scratch_reg(emitter);
    let done = &format!("{entry}_done");
    emitter.label_global(entry);
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter, 0), 8);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter, 1), 16);
    abi::emit_reg_move(emitter, result, abi::int_arg_reg_name(emitter, 1));
    abi::emit_call_label(emitter, is_managed);
    abi::emit_branch_if_int_result_zero(emitter, done);
    abi::emit_load_int_immediate(emitter, result, 16);
    abi::emit_call_label(emitter, "__rt_heap_alloc");
    abi::emit_reg_move(emitter, node, result);
    abi::load_at_offset(emitter, head, 8);
    abi::emit_load_from_address(emitter, result, head, 0);
    abi::emit_store_to_address(emitter, result, node, 0);
    abi::load_at_offset(emitter, result, 16);
    abi::emit_store_to_address(emitter, result, node, 8);
    abi::emit_store_to_address(emitter, node, head, 0);
    emitter.label(done);
    abi::load_at_offset(emitter, result, 16);
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

/// Drains every owner while accumulating new throws without replacing an earlier pending chain.
pub fn emit_release(emitter: &mut impl Emitter, entry: &str, release_owner: &str) {
    let result = abi::int_result_reg(emitter);
    let head = abi::secondary_scratch_reg(emitter);
    let next = abi::tertiary_scratch_reg(emitter);
    let again = &format!("{entry}_next");
    let done = &format!("{entry}_done");
    emitter.label_global(entry);
    abi::emit_frame_prologue(emitter, 48);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter, 0), 8);
    abi::emit_store_zero_to_local_slot(emitter, 24);
    emitter.label(again);
    abi::load_at_offset(emitter, head, 8);
    abi::emit_load_from_address(emitter, result, head, 0);
    abi::emit_branch_if_int_result_zero(emitter, done);
    abi::emit_load_from_address(emitter, next, result, 0);
    abi::emit_store_to_address(emitter, next, head, 0);
    abi::emit_load_from_address(emitter, next, result, 8);
    abi::store_at_offset(emitter, next, 16);
    abi::emit_call_label(emitter, "__rt_heap_free");
    abi::emit_symbol_address(emitter, abi::int_arg_reg_name(emitter, 0), release_owner);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter, 1), 16);
    abi::emit_call_label(emitter, "__rt_cleanup_preserve_exception");
    abi::load_at_offset(emitter, next, 24);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("orr {result}, {result}, {next}")), // preserve every newly caught cleanup throw
        Arch::X86_64 => emitter.instruction(&format!("or {result}, {next}")),   // preserve every newly caught cleanup throw
    }
    abi::store_at_offset(emitter, result, 24);
    abi::emit_jump(emitter, again);
    emitter.label(done);
    abi::load_at_offset(emitter, result, 24);
    abi::emit_frame_restore(emitter, 48);
    abi::emit_return(emitter);
}

const KEEP: &str = "__elephc_eval_callable_argument_keep";
const RELEASE: &str = "__elephc_eval_callable_arguments_release";
const VISITOR: &str = "__elephc_eval_callable_argument_frame_owners";
const ARM_HEAD: usize = 24;

/// Emits shared C-ABI adoption and bounded drain entries independently of candidate tables.
pub fn emit_eval_argument_owners(emitter: &mut impl Emitter) {
    emit_keep(emitter, KEEP, "__rt_gc_candidate_live");
    emit_release(emitter, RELEASE, "__rt_callable_descriptor_release");
    emit_visitor(emitter, VISITOR, "__rt_gc_frame_owner_slot");
}

/// Addresses the bridge's private head without touching its incoming argument registers.
fn head_address(emitter: &mut impl Emitter, register: &str, x86_context_offset: usize) {
    match emitter.arch() {
        Arch::AArch64 => abi::emit_load_int_immediate(emitter, register, ARM_HEAD as i64),
        Arch::X86_64 => {
            abi::emit_frame_slot_address(emitter, register, x86_context_offset + 8);
            return;
        }
    }
    emitter.instruction(&format!("add {register}, x29, {register}"));           // the head follows the borrowed eval context in every ARM bridge
}

/// Publishes one collection owner so native unwind and suspended-frame retirement can drain it.
pub fn begin_eval_argument_owners(
    emitter: &mut impl Emitter, x86_context_offset: usize, arm_footer: usize,
) {
    let head = abi::tertiary_scratch_reg(emitter);
    head_address(emitter, head, x86_context_offset);
    abi::emit_store_zero_to_address(emitter, head, 0);
    let record = eval_owner_record_offset(emitter, arm_footer);
    owner_records::publish_stack(emitter, head, record, Context {
        head: exception_state::CALL_FRAME_CHAIN.symbol(),
        cleanup: RELEASE,
        visitor: VISITOR,
    });
}

/// Transfers a cast's fresh descriptor into the current bridge's owner collection.
pub fn keep_eval_argument_owner(emitter: &mut impl Emitter, x86_context_offset: usize) {
    abi::emit_reg_move(emitter, abi::int_arg_reg_name(emitter, 1), abi::int_result_reg(emitter));
    head_address(emitter, abi::int_arg_reg_name(emitter, 0), x86_context_offset);
    abi::emit_call_label(emitter, KEEP);
}

/// Completes normal, failed-preparation and caught-throw exits before returning through Rust.
pub fn finish_eval_argument_owners(
    emitter: &mut impl Emitter, x86_context_offset: usize, arm_footer: usize,
    frame_bytes: usize, boxed_result: bool, label_prefix: &str,
) {
    let result = abi::int_result_reg(emitter);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("sub sp, x29, #{arm_footer}")), // discard any incomplete staging before bounded owner cleanup
        Arch::X86_64 => emitter.instruction(&format!("lea rsp, [rbp - {frame_bytes}]")), // reclaim the complete bridge frame after preparation failure
    }
    abi::emit_push_reg(emitter, result);
    let record = eval_owner_record_offset(emitter, arm_footer);
    let saved_record = emitter.secondary_scratch_reg();
    emitter.comment("detach temporary call operand owner");
    emitter.emit_temporary_stack_address(saved_record, record + 16);
    owner_records::unlink_record(emitter, exception_state::CALL_FRAME_CHAIN.symbol());
    head_address(emitter, abi::int_arg_reg_name(emitter, 0), x86_context_offset);
    abi::emit_call_label(emitter, RELEASE);
    let done = format!("{label_prefix}_callable_owners_done");
    abi::emit_branch_if_int_result_zero(emitter, &done);
    if boxed_result {
        emitter.emit_load_temporary_stack_slot(abi::int_arg_reg_name(emitter, 1), 0);
        abi::emit_symbol_address(emitter, abi::int_arg_reg_name(emitter, 0), "__rt_decref_mixed");
        abi::emit_call_label(emitter, "__rt_cleanup_preserve_exception");
    }
    abi::emit_load_int_immediate(emitter, result, 0);
    emitter.emit_store_to_sp(result, 0);
    emitter.label(&done);
    abi::emit_pop_reg(emitter, result);
}

/// Returns the temporary stack offset of the bridge's published owner record.
fn eval_owner_record_offset(emitter: &impl Emitter, arm_footer: usize) -> usize {
    if emitter.arch() == Arch::AArch64 { arm_footer + 32 } else { TRY_HANDLER_SLOT_SIZE }
}
