//! Purpose:
//! Transfers handler records between active slots and their saved stack.
//!
//! Called from:
//! - Native error and exception handler adapters.
//!
//! Key details:
//! - The caller supplies field order, native labels and final exception policy.

use crate::{Arch, Emitter};

/// Active error-handler fields in native saved-node order.
pub const ERROR_FIELDS: [&str; 6] = [
    "_php_error_handler_stack",
    "_php_error_handler_value",
    "_php_error_handler_callable",
    "_php_error_handler_mask",
    "_php_error_handler_context",
    "_php_error_handler_context_release",
];

/// Active exception-handler fields in native saved-node order.
pub const EXCEPTION_FIELDS: [&str; 5] = [
    "_php_exception_handler_stack",
    "_php_exception_handler_value",
    "_php_exception_handler_callable",
    "_php_exception_handler_context",
    "_php_exception_handler_context_release",
];

/// Frame offset of the pending exception owner shared with the host completion routine.
pub const PENDING: usize = 8;

/// Declares every active handler owner and saved-stack head managed by this module.
pub fn append_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    for symbol in ERROR_FIELDS.into_iter().chain(EXCEPTION_FIELDS) {
        out.push_str(&target.common(symbol, 8));
    }
}

/// Transfers active registration fields to an addressed suspension record.
pub fn emit_suspend(
    emitter: &mut impl Emitter,
    record: &str,
    scratch: &str,
    fields: &[(usize, &str)],
) {
    for &(offset, symbol) in fields {
        emitter.emit_load_symbol_to_reg(scratch, symbol, 0);
        emitter.emit_store_to_address(scratch, record, offset);
        emitter.emit_store_zero_to_symbol(symbol, 0);
    }
}

/// Moves saved registration fields back into active storage, retiring the frame's ownership.
pub fn emit_resume(
    emitter: &mut impl Emitter,
    record: &str,
    scratch: &str,
    fields: &[(usize, &str)],
) {
    for &(offset, symbol) in fields {
        emitter.emit_load_from_address(scratch, record, offset);
        emitter.emit_store_zero_to_address(record, offset);
        emitter.emit_store_reg_to_symbol(scratch, symbol, 0);
    }
}

/// Allocates a record for the previous handler state, leaving the pointer in the result register.
pub fn emit_allocate_node(emitter: &mut impl Emitter, fields: &[&str]) {
    emitter.emit_load_int_immediate(emitter.int_result_reg(), (fields.len() * 8) as i64);
    emitter.emit_call_label("__rt_heap_alloc");
}

/// Publishes a previous handler record into its stack after saving each active field.
/// Eval's C entry uses explicit displacement syntax for the node's link word.
pub fn emit_save_node(
    emitter: &mut impl Emitter, node: &str, scratch: &str, fields: &[&str], explicit_link_offset: bool,
) {
    for (index, symbol) in fields.iter().enumerate() {
        let offset = index * 8;
        emitter.emit_load_symbol_to_reg(scratch, symbol, 0);
        if explicit_link_offset && offset == 0 {
            match emitter.arch() {
                Arch::AArch64 => emitter.instruction(&format!("str {scratch}, [{node}, #0]")), // save the previous stack link
                Arch::X86_64 => emitter.instruction(&format!("mov QWORD PTR [{node} + 0], {scratch}")), // save the previous stack link
            }
        } else {
            emitter.emit_store_to_address(scratch, node, offset);
        }
    }
    emitter.emit_store_reg_to_symbol(node, fields[0], 0);
}

/// Releases a detached snapshot, keeping captured contexts alive until descriptors are gone.
pub fn emit_release<E: Emitter>(emitter: &mut E, prefix: &str, active: [&str; 4], finish: fn(&mut E, &str, usize)) {
    let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
    let result = emitter.int_result_reg();
    emitter.blank();
    emitter.label_global(&format!("{prefix}_release"));
    emitter.emit_frame_prologue(64);
    emitter.emit_store_zero_to_local_slot(PENDING);
    for (index, symbol) in active.into_iter().enumerate() {
        emitter.emit_load_symbol_to_reg(result, &symbol, 0);
        emitter.emit_store_to_address(result, stack, index * 8);
        emitter.emit_store_zero_to_symbol(symbol, 0);
    }
    for (offset, helper) in [(0, "__rt_decref_mixed"), (8, "__rt_callable_descriptor_release")] {
        let skip = format!("{prefix}_release_skip_{offset}");
        emitter.emit_load_from_address(result, stack, offset);
        emitter.emit_branch_if_int_result_zero(&skip);
        crate::cleanup::invoke::emit_guarded_cleanup_call(emitter, helper, result, PENDING);
        emitter.label(&skip);
    }
    let done = format!("{prefix}_release_done");
    emitter.emit_load_from_address(result, stack, 24);
    emitter.emit_branch_if_int_result_zero(&done);
    emitter.emit_reg_move(emitter.int_arg_reg_name(0), result);
    emitter.emit_load_from_address(emitter.int_arg_reg_name(1), stack, 16);
    emitter.emit_frame_slot_address(emitter.int_arg_reg_name(2), PENDING);
    emitter.emit_call_label("__rt_cleanup_invoke");
    emitter.label(&done);
    finish(emitter, &format!("{prefix}_release_return"), 64);
}

/// Clears the active handler before checking whether a previous registration exists.
pub fn emit_pop<E: Emitter>(emitter: &mut E, prefix: &str, fields: &[&str], finish: fn(&mut E, &str, usize)) {
    let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
    let result = emitter.int_result_reg();
    let scratch = emitter.secondary_scratch_reg();
    let done = format!("{prefix}_pop_done");
    emitter.blank();
    emitter.label_global(&format!("{prefix}_pop"));
    emitter.emit_frame_prologue(48);
    emitter.emit_store_zero_to_local_slot(PENDING);
    emitter.emit_load_int_immediate(result, 0);
    crate::cleanup::invoke::emit_guarded_cleanup_call(
        emitter,
        &format!("{prefix}_release"), result, PENDING,
    );
    emitter.emit_load_symbol_to_reg(result, fields[0], 0);
    emitter.emit_branch_if_int_result_zero(&done);
    emitter.emit_store_to_address(result, stack, 0);
    for (index, symbol) in fields.iter().enumerate() {
        emitter.emit_load_from_address(result, stack, 0);
        emitter.emit_load_from_address(scratch, result, index * 8);
        emitter.emit_store_reg_to_symbol(scratch, symbol, 0);
    }
    emitter.emit_load_from_address(result, stack, 0);
    emitter.emit_call_label("__rt_heap_free");
    emitter.label(&done);
    finish(emitter, &format!("{prefix}_pop_return"), 48);
}
