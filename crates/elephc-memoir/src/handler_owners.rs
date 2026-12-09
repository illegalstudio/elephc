//! Purpose:
//! Transfers handler records between active slots and their saved stack.
//!
//! Called from:
//! - Native error and exception handler adapters.
//!
//! Key details:
//! - The caller supplies field order, native labels and final exception policy.

use crate::{Arch, Emitter, RecordOffset, abi, frame_owners, gc_frame_slots, owner_records};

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
fn emit_suspend(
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
fn emit_resume(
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

const ACTIVATION_HEAD: &str = crate::exception_state::CALL_FRAME_CHAIN.symbol();
const SAVED_FIELDS: [(usize, &str); 4] = [
    (32, ERROR_FIELDS[1]),
    (40, ERROR_FIELDS[2]),
    (48, ERROR_FIELDS[4]),
    (56, ERROR_FIELDS[5]),
];

/// Emits a C-ABI descriptor invocation wrapper and its unwind cleanup callback.
pub fn emit_error_handler_invoke(emitter: &mut impl Emitter, diagnostic_file: [&str; 2]) {
    let arm = emitter.arch() == Arch::AArch64;
    let stack = if arm { "sp" } else { "rsp" };
    let scratch = if arm { "x10" } else { "r10" };
    let result = if arm { "x0" } else { "rax" };
    let arg0 = if arm { "x0" } else { "rdi" };
    let arg1 = if arm { "x1" } else { "rsi" };
    emitter.blank();
    emitter.label_global("__rt_error_handler_invoke");
    emit_frame_enter(emitter, 112);
    abi::emit_store_to_address(emitter, arg1, stack, 64);
    // A callback can call PHP code that republishes the diagnostic location. Keep the outer
    // call site on this invocation's frame so a later notice in the same prelude function
    // still names the user's file instead of the handler's callee.
    for (symbol, offset) in diagnostic_file.into_iter().zip([80, 88]) {
        abi::emit_load_symbol_to_reg(emitter, scratch, symbol, 0);
        abi::emit_store_to_address(emitter, scratch, stack, offset);
    }
    emit_suspend(emitter, stack, scratch, &SAVED_FIELDS);
    abi::emit_store_zero_to_address(emitter, stack, 72);
    emitter.emit_temporary_stack_address(result, 0);
    owner_records::publish_compact_stack(emitter, result, 0, ACTIVATION_HEAD, "__rt_error_handler_restore");
    abi::emit_load_from_address(emitter, arg0, stack, 40);
    abi::emit_load_from_address(emitter, arg1, stack, 64);
    crate::callables::layout::emit_load_descriptor_field(
        emitter, scratch, arg0, crate::callables::layout::DescriptorField::Invoker,
    );
    abi::emit_call_reg(emitter, scratch);
    abi::emit_store_to_address(emitter, result, stack, 72);
    abi::emit_reg_move(emitter, arg0, stack);
    abi::emit_call_label(emitter, "__rt_error_handler_restore");
    for (symbol, offset) in diagnostic_file.into_iter().zip([80, 88]) {
        abi::emit_load_from_address(emitter, scratch, stack, offset);
        abi::emit_store_reg_to_symbol(emitter, scratch, symbol, 0);
    }
    owner_records::pop_stack(emitter, 0, ACTIVATION_HEAD);
    abi::emit_load_from_address(emitter, result, stack, 72);
    emit_frame_leave(emitter, 112);
    emit_restore(emitter);
    // The saved PHP value and descriptor are independent owners. The optional
    // eval context uses its external release callback rather than a PHP heap slot.
    gc_frame_slots::emit_native_frame_owners(emitter, "__rt_gc_error_handler_frame_owners", &[32, 40, 72]);
}

/// Restores suspended owners or releases them when PHP installed a replacement handler.
fn emit_restore(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    let stack = if arm { "sp" } else { "rsp" };
    let scratch = if arm { "x10" } else { "r10" };
    let record = if arm { "x11" } else { "r11" };
    let arg0 = if arm { "x0" } else { "rdi" };
    emitter.blank();
    emitter.label_global("__rt_error_handler_restore");
    emit_frame_enter(emitter, 32);
    abi::emit_store_to_address(emitter, arg0, stack, 0);
    abi::emit_load_symbol_to_reg(emitter, scratch, ERROR_FIELDS[2], 0);
    if arm {
        emitter.instruction("cbnz x10, __rt_error_handler_discard");            // keep any replacement installed by the callback
    } else {
        emitter.instruction("test r10, r10");                                   // inspect the post-callback active registration
        emitter.instruction("jnz __rt_error_handler_discard");                  // keep any replacement installed by the callback
    }
    abi::emit_load_from_address(emitter, record, stack, 0);
    emit_resume(emitter, record, scratch, &SAVED_FIELDS);
    emit_frame_leave(emitter, 32);

    emitter.label("__rt_error_handler_discard");
    for (offset, helper) in [(32, "__rt_decref_mixed"), (40, "__rt_callable_descriptor_release")] {
        abi::emit_load_from_address(emitter, record, stack, 0);
        frame_owners::emit_take_addressed(emitter, record, RecordOffset::new(offset));
        abi::emit_call_label(emitter, helper);
    }
    abi::emit_load_from_address(emitter, record, stack, 0);
    abi::emit_load_from_address(emitter, scratch, record, 56);
    if arm {
        emitter.instruction("cbz x10, __rt_error_handler_restore_done");        // native registrations have no eval context release callback
    } else {
        emitter.instruction("test r10, r10");                                   // inspect the optional eval context release callback
        emitter.instruction("jz __rt_error_handler_restore_done");              // native registrations have no eval context owner
    }
    abi::emit_load_from_address(emitter, arg0, record, 48);
    abi::emit_store_zero_to_address(emitter, record, 48);
    abi::emit_store_zero_to_address(emitter, record, 56);
    abi::emit_call_reg(emitter, scratch);
    emitter.label("__rt_error_handler_restore_done");
    emit_frame_leave(emitter, 32);
}

/// Creates aligned storage with standard frame linkage on every supported target.
fn emit_frame_enter(emitter: &mut impl Emitter, size: usize) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("sub sp, sp, #{size}"));               // reserve aligned helper storage
            emitter.instruction(&format!("stp x29, x30, [sp, #{}]", size - 16)); // preserve caller frame linkage
            emitter.instruction(&format!("add x29, sp, #{}", size - 16));       // establish the helper frame pointer
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve caller linkage and align nested calls
            emitter.instruction("mov rbp, rsp");                                // establish stable helper frame linkage
            emitter.instruction(&format!("sub rsp, {size}"));                   // reserve aligned helper storage
        }
    }
}

/// Releases helper storage and returns without changing the result register.
fn emit_frame_leave(emitter: &mut impl Emitter, size: usize) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", size - 16)); // restore caller frame linkage
            emitter.instruction(&format!("add sp, sp, #{size}"));               // release aligned helper storage
        }
        Arch::X86_64 => {
            emitter.instruction("leave");                                       // restore the caller frame and stack pointer
        }
    }
    emitter.instruction("ret");                                                 // return the callback result or finish unwind cleanup
}
