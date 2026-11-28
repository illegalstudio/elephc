//! Purpose:
//! Emits shared runtime throw sequences for helpers that raise a Throwable with a static
//! message (`ValueError`, or any class through the class-parameterized variants).
//! Keeps exception object allocation details out of individual helper loops.
//!
//! Called from:
//! - `crate::codegen_support::runtime::strings::mb_strlen`.
//! - `crate::codegen_support::runtime::strings::str_offset_set` (plain `Error`).
//! - `crate::codegen_support::runtime::strings::iconv::call` (owned-message variant).
//!
//! Key details:
//! - The emitted sequence does not return; it publishes `_exc_value` and enters the unwinder.
//! - The owned-message variants hand a runtime-owned string to the exception, so a message
//!   computed at run time (such as one quoting the caller's argument) needs no static symbol.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;

/// Emits an ARM64 `ValueError` throw using a static message symbol.
///
/// Allocates all declared Throwable properties, stamps the per-program `ValueError`
/// class id, stores the message pointer/length and zero code, then jumps to
/// `__rt_throw_current`.
pub(in crate::codegen_support::runtime) fn emit_throw_value_error_aarch64(
    emitter: &mut Emitter,
    message_symbol: &str,
    message_len: usize,
) {
    emit_throw_static_message_aarch64(
        emitter,
        "_spl_value_error_class_id",
        message_symbol,
        message_len,
    );
}

/// Emits an ARM64 throw of the Throwable class named by `class_id_symbol` with a static message.
///
/// Allocates the Throwable payload, stamps the per-program class id read from
/// `class_id_symbol`, stores the message pointer/length and zero code, then jumps to
/// `__rt_throw_current`. Never returns.
pub(in crate::codegen_support::runtime) fn emit_throw_static_message_aarch64(
    emitter: &mut Emitter,
    class_id_symbol: &str,
    message_symbol: &str,
    message_len: usize,
) {
    crate::codegen_support::throwable_layout::emit_allocate(emitter, crate::codegen_support::throwable_layout::PAYLOAD_SIZE);
    emitter.instruction("mov x9, #6");                                          // heap kind 6 = object instance
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp allocation as a runtime object
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the new object to its PHP object handle
    abi::emit_symbol_address(emitter, "x9", class_id_symbol);
    emitter.instruction("ldr x9, [x9]");                                        // load the Throwable's runtime class id for this program
    emitter.instruction("str x9, [x0]");                                        // store class id at the object header
    abi::emit_symbol_address(emitter, "x9", message_symbol);
    crate::codegen_support::throwable_layout::emit_throwable_message_ptr_store(emitter, "x0", "x9");                                    // store static ValueError message pointer
    emitter.instruction(&format!("mov x9, #{}", message_len));                  // load static ValueError message length
    crate::codegen_support::throwable_layout::emit_throwable_message_len_store(emitter, "x0", "x9");                                   // store exception message length
    emitter.instruction("str xzr, [x0, #24]");                                  // exception code defaults to zero
    crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(emitter, "x0");
    emitter.instruction(&format!("str xzr, [x0, #{}]", crate::codegen_support::throwable_layout::PREVIOUS_OFFSET)); // previous defaults to null
    abi::emit_symbol_address(emitter, "x9", "_exc_value");
    emitter.instruction("str x0, [x9]");                                        // publish the active exception object
    emitter.instruction("b __rt_throw_current");                                // enter the standard exception unwinder
}

/// Emits an ARM64 `ValueError` throw whose message is the owned string in `x1`/`x2`.
///
/// The message must already be runtime-owned (for example returned by
/// `__rt_str_persist`); the exception takes it over, exactly as a user-constructed
/// exception owns its message string. The sequence does not return.
pub(in crate::codegen_support::runtime) fn emit_throw_value_error_owned_message_aarch64(
    emitter: &mut Emitter,
) {
    emitter.instruction("stp x1, x2, [sp, #-16]!");                             // keep the owned message across the exception allocation
    crate::codegen_support::throwable_layout::emit_allocate(emitter, crate::codegen_support::throwable_layout::PAYLOAD_SIZE);
    emitter.instruction("mov x9, #6");                                          // heap kind 6 = object instance
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp allocation as a runtime object
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the new object to its PHP object handle
    abi::emit_symbol_address(emitter, "x9", "_spl_value_error_class_id");
    emitter.instruction("ldr x9, [x9]");                                        // load ValueError's runtime class id for this program
    emitter.instruction("str x9, [x0]");                                        // store class id at the object header
    emitter.instruction("ldp x9, x10, [sp], #16");                              // reload the owned message pointer and length
    crate::codegen_support::throwable_layout::emit_throwable_message_ptr_store(emitter, "x0", "x9");                                    // the exception takes over the owned message pointer
    crate::codegen_support::throwable_layout::emit_throwable_message_len_store(emitter, "x0", "x10");                                  // store the exception message length
    emitter.instruction("str xzr, [x0, #24]");                                  // exception code defaults to zero
    crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(emitter, "x0");
    emitter.instruction(&format!("str xzr, [x0, #{}]", crate::codegen_support::throwable_layout::PREVIOUS_OFFSET)); // previous defaults to null
    abi::emit_symbol_address(emitter, "x9", "_exc_value");
    emitter.instruction("str x0, [x9]");                                        // publish the active exception object
    emitter.instruction("b __rt_throw_current");                                // enter the standard exception unwinder
}

/// Emits an x86_64 Linux `ValueError` throw whose message is the owned string in `rax`/`rdx`.
///
/// Same ownership contract as the ARM64 variant; the sequence does not return.
pub(in crate::codegen_support::runtime) fn emit_throw_value_error_owned_message_x86_64(
    emitter: &mut Emitter,
) {
    emitter.instruction("push rbp");                                            // preserve caller frame pointer for exception allocation
    emitter.instruction("mov rbp, rsp");                                        // establish aligned helper frame
    emitter.instruction("sub rsp, 16");                                         // reserve slots for the owned message across the allocation
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the owned message pointer across the allocation
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the owned message length across the allocation
    crate::codegen_support::throwable_layout::emit_allocate(emitter, crate::codegen_support::throwable_layout::PAYLOAD_SIZE);
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))); // stamp the canonical x86_64 heap-kind word (magic + kind 6 throwable)
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp allocation as a runtime object
    emitter.instruction("call __rt_object_handle_acquire");                     // bind the new object to its PHP object handle
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_value_error_class_id", 0); // load ValueError's runtime class id for this program
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store class id at the object header
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the owned message pointer
    crate::codegen_support::throwable_layout::emit_throwable_message_ptr_store(emitter, "rax", "r10");                        // the exception takes over the owned message pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the owned message length
    crate::codegen_support::throwable_layout::emit_throwable_message_len_store(emitter, "rax", "r10");                       // store the exception message length
    emitter.instruction("mov QWORD PTR [rax + 24], 0");                         // exception code defaults to zero
    crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(emitter, "rax");
    emitter.instruction(&format!("mov QWORD PTR [rax + {}], 0", crate::codegen_support::throwable_layout::PREVIOUS_OFFSET)); // previous defaults to null
    abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);             // publish the active exception object
    emitter.instruction("mov rsp, rbp");                                        // release helper frame before throwing
    emitter.instruction("pop rbp");                                             // restore caller frame pointer before throwing
    emitter.instruction("jmp __rt_throw_current");                              // enter the standard exception unwinder
}

/// Emits an x86_64 Linux `ValueError` throw using a static message symbol.
///
/// Preserves `rbp`, aligns the nested allocation call, writes the standard
/// Throwable payload layout, and jumps to `__rt_throw_current` without returning.
pub(in crate::codegen_support::runtime) fn emit_throw_value_error_x86_64(
    emitter: &mut Emitter,
    message_symbol: &str,
    message_len: usize,
) {
    emit_throw_static_message_x86_64(
        emitter,
        "_spl_value_error_class_id",
        message_symbol,
        message_len,
    );
}

/// Emits an x86_64 Linux throw of the Throwable class named by `class_id_symbol` with a
/// static message.
///
/// Preserves `rbp`, aligns the nested allocation call, writes the standard Throwable payload
/// layout, and jumps to `__rt_throw_current` without returning.
pub(in crate::codegen_support::runtime) fn emit_throw_static_message_x86_64(
    emitter: &mut Emitter,
    class_id_symbol: &str,
    message_symbol: &str,
    message_len: usize,
) {
    emitter.instruction("push rbp");                                            // preserve caller frame pointer for exception allocation
    emitter.instruction("mov rbp, rsp");                                        // establish aligned helper frame
    emitter.instruction("sub rsp, 16");                                         // keep the nested heap allocation call 16-byte aligned
    crate::codegen_support::throwable_layout::emit_allocate(emitter, crate::codegen_support::throwable_layout::PAYLOAD_SIZE);
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))); // stamp the canonical x86_64 heap-kind word (magic + kind 6 throwable)
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp allocation as a runtime object
    emitter.instruction("call __rt_object_handle_acquire");                     // bind the new object to its PHP object handle
    abi::emit_load_symbol_to_reg(emitter, "r10", class_id_symbol, 0);           // load the Throwable's runtime class id for this program
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store class id at the object header
    abi::emit_symbol_address(emitter, "r10", message_symbol);                   // materialize static ValueError message pointer
    crate::codegen_support::throwable_layout::emit_throwable_message_ptr_store(emitter, "rax", "r10");                        // store static ValueError message pointer
    crate::codegen_support::throwable_layout::emit_throwable_message_len_store(emitter, "rax", &message_len.to_string()); // store static ValueError message length
    emitter.instruction("mov QWORD PTR [rax + 24], 0");                         // exception code defaults to zero
    crate::codegen_support::sentinels::emit_throwable_creation_line_unknown(emitter, "rax");
    emitter.instruction(&format!("mov QWORD PTR [rax + {}], 0", crate::codegen_support::throwable_layout::PREVIOUS_OFFSET)); // previous defaults to null
    abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);             // publish the active exception object
    emitter.instruction("mov rsp, rbp");                                        // release helper frame before throwing
    emitter.instruction("pop rbp");                                             // restore caller frame pointer before throwing
    emitter.instruction("jmp __rt_throw_current");                              // enter the standard exception unwinder
}
