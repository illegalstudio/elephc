//! Purpose:
//! Emits the shared "raise a static-message throwable from a runtime helper" sequence.
//!
//! Called from:
//! - Runtime array/string helpers (`mixed_abs.rs`, `arrays/range.rs`) that detect a
//!   non-numeric argument or an invalid `range()` step at runtime.
//!
//! Key details:
//! - The sequence allocates the 56-byte throwable payload, stamps it as heap kind 6
//!   (object), stores the class id loaded from `class_id_symbol`, the static message
//!   pointer/length, publishes the exception to `_exc_value`, and branches to
//!   `__rt_throw_current`. The caller must have already released its own stack frame.
//! - This mirrors the SplFixedArray-local throw emitters; it lives here so non-SPL
//!   runtime helpers can raise PHP's own `TypeError`/`ValueError` wording without
//!   duplicating the sequence.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits a throw of a static-message exception with the class id read from `class_id_symbol`
/// and the message bytes at `message_symbol` (`message_len` bytes).
///
/// The caller's frame must already be torn down; this sequence does not return.
/// Clobbers the argument/scratch registers on both architectures.
pub(crate) fn emit_throw_static_exception(
    emitter: &mut Emitter,
    class_id_symbol: &str,
    message_symbol: &str,
    message_len: usize,
) {
    if emitter.target.arch == Arch::X86_64 {
        emit_throw_static_exception_x86_64(emitter, class_id_symbol, message_symbol, message_len);
        return;
    }
    emitter.instruction("mov x0, #56");                                         // request Throwable payload storage (message/code/previous)
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the exception object payload
    emitter.instruction("mov x9, #6");                                          // heap kind 6 = object instance
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp allocation as a runtime object
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the new object to its PHP object handle
    abi::emit_symbol_address(emitter, "x9", class_id_symbol);
    emitter.instruction("ldr x9, [x9]");                                        // load the exception class id for this program
    emitter.instruction("str x9, [x0]");                                        // store class id at object header
    abi::emit_symbol_address(emitter, "x9", message_symbol);
    emitter.instruction("str x9, [x0, #8]");                                    // store static exception message pointer
    emitter.instruction(&format!("mov x9, #{}", message_len));                  // load static exception message length
    emitter.instruction("str x9, [x0, #16]");                                   // store exception message length
    emitter.instruction("str xzr, [x0, #24]");                                  // exception code defaults to zero
    emitter.instruction("str xzr, [x0, #40]");                                  // previous defaults to null
    crate::codegen_support::sentinels::emit_throwable_creation_line_from_call_site(emitter, "x0");
    abi::emit_symbol_address(emitter, "x9", "_exc_value");
    emitter.instruction("str x0, [x9]");                                        // publish the active exception object
    emitter.instruction("b __rt_throw_current");                                // enter the standard exception unwinder
}

/// Emits a throw of a runtime-built message with the class id read from `class_id_symbol`.
///
/// The message pointer/length must already sit in the target's string-result registers
/// (AArch64 `x1`/`x2`, x86_64 `rax`/`rdx`) and must be persisted heap storage. The caller's
/// frame must already be torn down; this sequence does not return. Mirrors
/// [`emit_throw_static_exception`] but takes the message from registers instead of a symbol.
pub(crate) fn emit_throw_dynamic_message_exception(emitter: &mut Emitter, class_id_symbol: &str) {
    if emitter.target.arch == Arch::X86_64 {
        emit_throw_dynamic_message_exception_x86_64(emitter, class_id_symbol);
        return;
    }
    emitter.instruction("stp x1, x2, [sp, #-16]!");                             // park the runtime message across the allocation calls below
    emitter.instruction("mov x0, #56");                                         // request Throwable payload storage (message/code/previous)
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the exception object payload
    emitter.instruction("mov x9, #6");                                          // heap kind 6 = object instance
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp allocation as a runtime object
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the new object to its PHP object handle
    abi::emit_symbol_address(emitter, "x9", class_id_symbol);
    emitter.instruction("ldr x9, [x9]");                                        // load the exception class id for this program
    emitter.instruction("str x9, [x0]");                                        // store class id at object header
    emitter.instruction("ldp x9, x10, [sp], #16");                              // restore the runtime message pointer/length
    emitter.instruction("str x9, [x0, #8]");                                    // store runtime exception message pointer
    emitter.instruction("str x10, [x0, #16]");                                  // store runtime exception message length
    emitter.instruction("str xzr, [x0, #24]");                                  // exception code defaults to zero
    emitter.instruction("str xzr, [x0, #40]");                                  // previous defaults to null
    crate::codegen_support::sentinels::emit_throwable_creation_line_from_call_site(emitter, "x0");
    abi::emit_symbol_address(emitter, "x9", "_exc_value");
    emitter.instruction("str x0, [x9]");                                        // publish the active exception object
    emitter.instruction("b __rt_throw_current");                                // enter the standard exception unwinder
}

/// Emits the x86_64 variant of [`emit_throw_dynamic_message_exception`].
///
/// The message pointer/length must sit in `rax`/`rdx` on entry. The caller's frame must
/// already be torn down; this sequence does not return.
fn emit_throw_dynamic_message_exception_x86_64(emitter: &mut Emitter, class_id_symbol: &str) {
    // Same alignment contract as the static variant: this sequence starts at offset 0 from a
    // torn-down frame, so the prologue below lands every `call` on the SysV 16-byte alignment
    // the runtime audit requires (pinned by `every_x86_64_runtime_call_site_is_sysv_aligned`).
    emitter.instruction("push rbp");                                            // re-establish a frame for the allocation calls below
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 32");                                         // park slots, keeping the nested calls 16-byte aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // park the runtime message pointer across the allocation calls
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // park the runtime message length across the allocation calls
    emitter.instruction("mov rax, 56");                                         // request Throwable payload storage (message/code/previous)
    emitter.instruction("call __rt_heap_alloc");                                // allocate the exception object payload
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))); // stamp the canonical x86_64 heap-kind word (magic + kind 6 throwable)
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp allocation as a runtime object
    emitter.instruction("call __rt_object_handle_acquire");                     // bind the new object to its PHP object handle
    abi::emit_load_symbol_to_reg(emitter, "r10", class_id_symbol, 0);           // load the exception class id for this program
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store class id at object header
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // restore the runtime message pointer
    emitter.instruction("mov QWORD PTR [rax + 8], r10");                        // store runtime exception message pointer
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // restore the runtime message length
    emitter.instruction("mov QWORD PTR [rax + 16], r10");                       // store runtime exception message length
    emitter.instruction("mov QWORD PTR [rax + 24], 0");                         // exception code defaults to zero
    emitter.instruction("mov QWORD PTR [rax + 40], 0");                         // previous defaults to null
    crate::codegen_support::sentinels::emit_throwable_creation_line_from_call_site(emitter, "rax");
    abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);             // publish the active exception object
    emitter.instruction("jmp __rt_throw_current");                              // enter the standard exception unwinder
}

/// Emits the x86_64 variant of [`emit_throw_static_exception`].
///
/// The caller's frame must already be torn down; this sequence does not return.
fn emit_throw_static_exception_x86_64(
    emitter: &mut Emitter,
    class_id_symbol: &str,
    message_symbol: &str,
    message_len: usize,
) {
    // The caller tears its own frame down before branching here, so this sequence starts at
    // offset 0 from the helper entry; the prologue below lands every `call` on the SysV
    // 16-byte alignment the runtime audit requires (pinned by
    // `every_x86_64_runtime_call_site_is_sysv_aligned`). It never returns.
    emitter.instruction("push rbp");                                            // re-establish a frame for the allocation calls below
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 16");                                         // keep the nested heap allocation call 16-byte aligned
    emitter.instruction("mov rax, 56");                                         // request Throwable payload storage (message/code/previous)
    emitter.instruction("call __rt_heap_alloc");                                // allocate the exception object payload
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))); // stamp the canonical x86_64 heap-kind word (magic + kind 6 throwable)
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp allocation as a runtime object
    emitter.instruction("call __rt_object_handle_acquire");                     // bind the new object to its PHP object handle
    abi::emit_load_symbol_to_reg(emitter, "r10", class_id_symbol, 0);           // load the exception class id for this program
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store class id at object header
    abi::emit_symbol_address(emitter, "r10", message_symbol);                   // materialize static exception message pointer
    emitter.instruction("mov QWORD PTR [rax + 8], r10");                        // store static exception message pointer
    emitter.instruction(&format!("mov QWORD PTR [rax + 16], {}", message_len)); // store static exception message length
    emitter.instruction("mov QWORD PTR [rax + 24], 0");                         // exception code defaults to zero
    emitter.instruction("mov QWORD PTR [rax + 40], 0");                         // previous defaults to null
    crate::codegen_support::sentinels::emit_throwable_creation_line_from_call_site(emitter, "rax");
    abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);             // publish the active exception object
    emitter.instruction("jmp __rt_throw_current");                              // enter the standard exception unwinder
}
