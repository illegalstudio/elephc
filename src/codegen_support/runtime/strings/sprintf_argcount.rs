//! Purpose:
//! Emits `__rt_sprintf_argcount_throw`, the catchable error `__rt_sprintf` raises when its
//! format string references more arguments than the caller supplied.
//!
//! Called from:
//! - `crate::codegen_support::runtime::strings::sprintf::emit_sprintf()`, which emits it next
//!   to `__rt_sprintf` for both architectures.
//!
//! Key details:
//! - PHP keeps formatting past a missing argument to find the highest one the format needs,
//!   then raises one error: `ArgumentCountError: N arguments are required, M given` for
//!   `sprintf()`/`printf()`/`fprintf()` (counting their leading non-format arguments), and
//!   `ValueError: The arguments array must contain N items, M given` for the array forms.
//! - The message is built in this helper's frame, copied into an owned heap string, and
//!   becomes the Throwable's message. The helper never returns: it publishes `_exc_value`
//!   and enters `__rt_throw_current`, whose `longjmp` discards every frame below the handler.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::data::{
    SPRINTF_ARGCOUNT_GIVEN, SPRINTF_ARGCOUNT_REQUIRED, SPRINTF_ARRAY_COUNT_ITEMS,
    SPRINTF_ARRAY_COUNT_PREFIX,
};

/// Emits `__rt_sprintf_argcount_throw` for the current target.
///
/// # Input
/// - `x0`/`rdi`: highest missing 0-based argument index the format referenced
/// - `x1`/`rsi`: number of argument records the caller supplied
/// - `x2`/`rdx`: arguments the PHP function takes before its values (`1` for `sprintf()` and
///   `printf()`, `2` for `fprintf()`); `0` selects the array form (`vsprintf()` and friends)
pub(super) fn emit_sprintf_argcount_throw(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: sprintf_argcount_throw ---");
    emitter.label_global("__rt_sprintf_argcount_throw");
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
    } else {
        emit_aarch64(emitter);
    }
}

/// Emits the AArch64 body. Frame (208 bytes): `sp+0..127` message buffer, `sp+128..148`
/// `__rt_itoa_into` window, `sp+160` saved x29/x30, `sp+176` x19/x20, `sp+192` x21/x22.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #208");                                    // reserve the message buffer, digit window, and saved registers
    emitter.instruction("stp x29, x30, [sp, #160]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #160");                                   // establish the helper frame
    emitter.instruction("stp x19, x20, [sp, #176]");                            // preserve the registers holding the two counts
    emitter.instruction("stp x21, x22, [sp, #192]");                            // preserve the registers holding the mode and cursor
    emitter.instruction("add x19, x0, x2");                                     // highest missing index plus the leading arguments
    emitter.instruction("add x19, x19, #1");                                    // required count = highest missing index + leading arguments + 1
    emitter.instruction("add x20, x1, x2");                                     // given count = supplied records + leading arguments
    emitter.instruction("mov x21, x2");                                         // remember the mode (0 = arguments array)
    emitter.instruction("mov x22, sp");                                         // message cursor starts at the buffer base
    emitter.instruction("cbnz x21, __rt_sprintf_argcount_counted");             // variadic forms use the ArgumentCountError wording
    emit_copy_symbol_aarch64(emitter, "array_prefix", "_sprintf_array_count_prefix", SPRINTF_ARRAY_COUNT_PREFIX.len());
    emit_copy_number_aarch64(emitter, "array_required", "x19");
    emit_copy_symbol_aarch64(emitter, "array_items", "_sprintf_array_count_items", SPRINTF_ARRAY_COUNT_ITEMS.len());
    emit_copy_number_aarch64(emitter, "array_given", "x20");
    emitter.instruction("b __rt_sprintf_argcount_suffix");                      // both wordings end with " given"
    emitter.label("__rt_sprintf_argcount_counted");
    emit_copy_number_aarch64(emitter, "required", "x19");
    emit_copy_symbol_aarch64(emitter, "required_text", "_sprintf_argcount_required", SPRINTF_ARGCOUNT_REQUIRED.len());
    emit_copy_number_aarch64(emitter, "given", "x20");
    emitter.label("__rt_sprintf_argcount_suffix");
    emit_copy_symbol_aarch64(emitter, "given_text", "_sprintf_argcount_given", SPRINTF_ARGCOUNT_GIVEN.len());

    emitter.instruction("mov x1, sp");                                          // message bytes start at the buffer base
    emitter.instruction("sub x2, x22, x1");                                     // message byte length
    emitter.instruction("bl __rt_str_persist");                                 // copy the message into an owned heap string
    emitter.instruction("mov x19, x1");                                         // keep the owned message pointer across allocation
    emitter.instruction("mov x20, x2");                                         // keep the owned message length across allocation
    emitter.instruction("mov x0, #56");                                         // request Throwable payload storage (message/code/previous)
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the Throwable object payload
    emitter.instruction("mov x9, #6");                                          // heap kind 6 = object instance
    emitter.instruction("str x9, [x0, #-8]");                                   // stamp allocation as a runtime object
    emitter.instruction("bl __rt_object_handle_acquire");                       // bind the new object to its PHP object handle
    emitter.instruction("cbz x21, __rt_sprintf_argcount_value_error");          // the arguments-array form raises ValueError
    abi::emit_load_symbol_to_reg(emitter, "x9", "_spl_argument_count_error_class_id", 0);
    emitter.instruction("b __rt_sprintf_argcount_have_class");                  // class id resolved
    emitter.label("__rt_sprintf_argcount_value_error");
    abi::emit_load_symbol_to_reg(emitter, "x9", "_spl_value_error_class_id", 0);
    emitter.label("__rt_sprintf_argcount_have_class");
    emitter.instruction("str x9, [x0]");                                        // store class id at the object header
    emitter.instruction("stp x19, x20, [x0, #8]");                              // the Throwable owns the message pointer and length
    emitter.instruction("str xzr, [x0, #24]");                                  // exception code defaults to zero
    crate::codegen_support::sentinels::emit_throwable_creation_line_from_call_site(emitter, "x0");
    emitter.instruction("str xzr, [x0, #40]");                                  // previous defaults to null
    abi::emit_symbol_address(emitter, "x9", "_exc_value");
    emitter.instruction("str x0, [x9]");                                        // publish the active exception object
    emitter.instruction("ldp x19, x20, [sp, #176]");                            // restore the caller's x19/x20
    emitter.instruction("ldp x21, x22, [sp, #192]");                            // restore the caller's x21/x22
    emitter.instruction("ldp x29, x30, [sp, #160]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #208");                                    // release the helper frame
    emitter.instruction("b __rt_throw_current");                                // enter the standard exception unwinder
}

/// Emits an AArch64 copy of a static message fragment to the cursor in `x22`.
fn emit_copy_symbol_aarch64(emitter: &mut Emitter, name: &str, symbol: &str, len: usize) {
    abi::emit_symbol_address(emitter, "x10", symbol);
    emitter.instruction(&format!("mov x11, #{}", len));                         // fragment byte length
    emit_copy_loop_aarch64(emitter, name);
}

/// Emits an AArch64 decimal rendering of `value_reg` appended at the cursor in `x22`.
fn emit_copy_number_aarch64(emitter: &mut Emitter, name: &str, value_reg: &str) {
    emitter.instruction(&format!("mov x0, {}", value_reg));                     // count to render
    emitter.instruction("add x1, sp, #128");                                    // 21-byte digit window inside the helper frame
    emitter.instruction("bl __rt_itoa_into");                                   // x0 = digits, x1 = digit count
    emitter.instruction("mov x10, x0");                                         // copy source = rendered digits
    emitter.instruction("mov x11, x1");                                         // copy length = digit count
    emit_copy_loop_aarch64(emitter, name);
}

/// Emits an AArch64 loop copying `x11` bytes from `x10` to the cursor in `x22`.
fn emit_copy_loop_aarch64(emitter: &mut Emitter, name: &str) {
    emitter.label(&format!("__rt_sprintf_argcount_{}_copy", name));
    emitter.instruction(&format!("cbz x11, __rt_sprintf_argcount_{}_done", name)); // fragment copied
    emitter.instruction("ldrb w12, [x10], #1");                                 // load the next fragment byte
    emitter.instruction("strb w12, [x22], #1");                                 // append it to the message
    emitter.instruction("sub x11, x11, #1");                                    // one byte fewer to copy
    emitter.instruction(&format!("b __rt_sprintf_argcount_{}_copy", name));     // keep copying
    emitter.label(&format!("__rt_sprintf_argcount_{}_done", name));
}

/// Emits the x86_64 body. Frame: `[rsp+0..127]` message buffer, `[rsp+128..148]`
/// `__rt_itoa_into` window, under the pushed rbx/r12/r13/r14.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("push rbx");                                            // preserve the register holding the message cursor
    emitter.instruction("push r12");                                            // preserve the register holding the required count
    emitter.instruction("push r13");                                            // preserve the register holding the given count
    emitter.instruction("push r14");                                            // preserve the register holding the mode
    emitter.instruction("sub rsp, 160");                                        // message buffer and digit window; keeps calls 16-byte aligned
    emitter.instruction("lea r12, [rdi + rdx + 1]");                            // required count = highest missing index + leading arguments + 1
    emitter.instruction("lea r13, [rsi + rdx]");                                // given count = supplied records + leading arguments
    emitter.instruction("mov r14, rdx");                                        // remember the mode (0 = arguments array)
    emitter.instruction("mov rbx, rsp");                                        // message cursor starts at the buffer base
    emitter.instruction("test r14, r14");                                       // arguments-array form?
    emitter.instruction("jnz __rt_sprintf_argcount_counted_x64");               // no → the ArgumentCountError wording
    emit_copy_symbol_x86_64(emitter, "array_prefix", "_sprintf_array_count_prefix", SPRINTF_ARRAY_COUNT_PREFIX.len());
    emit_copy_number_x86_64(emitter, "array_required", "r12");
    emit_copy_symbol_x86_64(emitter, "array_items", "_sprintf_array_count_items", SPRINTF_ARRAY_COUNT_ITEMS.len());
    emit_copy_number_x86_64(emitter, "array_given", "r13");
    emitter.instruction("jmp __rt_sprintf_argcount_suffix_x64");                // both wordings end with " given"
    emitter.label("__rt_sprintf_argcount_counted_x64");
    emit_copy_number_x86_64(emitter, "required", "r12");
    emit_copy_symbol_x86_64(emitter, "required_text", "_sprintf_argcount_required", SPRINTF_ARGCOUNT_REQUIRED.len());
    emit_copy_number_x86_64(emitter, "given", "r13");
    emitter.label("__rt_sprintf_argcount_suffix_x64");
    emit_copy_symbol_x86_64(emitter, "given_text", "_sprintf_argcount_given", SPRINTF_ARGCOUNT_GIVEN.len());

    emitter.instruction("mov rax, rsp");                                        // message bytes start at the buffer base
    emitter.instruction("mov rdx, rbx");                                        // message cursor
    emitter.instruction("sub rdx, rax");                                        // message byte length
    emitter.instruction("call __rt_str_persist");                               // copy the message into an owned heap string
    emitter.instruction("mov r12, rax");                                        // keep the owned message pointer across allocation
    emitter.instruction("mov r13, rdx");                                        // keep the owned message length across allocation
    emitter.instruction("mov rax, 56");                                         // request Throwable payload storage (message/code/previous)
    emitter.instruction("call __rt_heap_alloc");                                // allocate the Throwable object payload
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(6))); // stamp the canonical x86_64 heap-kind word (magic + kind 6 throwable)
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp allocation as a runtime object
    emitter.instruction("call __rt_object_handle_acquire");                     // bind the new object to its PHP object handle
    emitter.instruction("test r14, r14");                                       // arguments-array form?
    emitter.instruction("jz __rt_sprintf_argcount_value_error_x64");            // yes → ValueError
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_argument_count_error_class_id", 0);
    emitter.instruction("jmp __rt_sprintf_argcount_have_class_x64");            // class id resolved
    emitter.label("__rt_sprintf_argcount_value_error_x64");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_spl_value_error_class_id", 0);
    emitter.label("__rt_sprintf_argcount_have_class_x64");
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store class id at the object header
    emitter.instruction("mov QWORD PTR [rax + 8], r12");                        // the Throwable owns the message pointer
    emitter.instruction("mov QWORD PTR [rax + 16], r13");                       // store the message length
    emitter.instruction("mov QWORD PTR [rax + 24], 0");                         // exception code defaults to zero
    crate::codegen_support::sentinels::emit_throwable_creation_line_from_call_site(emitter, "rax");
    emitter.instruction("mov QWORD PTR [rax + 40], 0");                         // previous defaults to null
    abi::emit_store_reg_to_symbol(emitter, "rax", "_exc_value", 0);             // publish the active exception object
    emitter.instruction("add rsp, 160");                                        // release the message buffer and digit window
    emitter.instruction("pop r14");                                             // restore the caller's r14
    emitter.instruction("pop r13");                                             // restore the caller's r13
    emitter.instruction("pop r12");                                             // restore the caller's r12
    emitter.instruction("pop rbx");                                             // restore the caller's rbx
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before throwing
    emitter.instruction("jmp __rt_throw_current");                              // enter the standard exception unwinder
}

/// Emits an x86_64 copy of a static message fragment to the cursor in `rbx`.
fn emit_copy_symbol_x86_64(emitter: &mut Emitter, name: &str, symbol: &str, len: usize) {
    abi::emit_symbol_address(emitter, "rsi", symbol);
    emitter.instruction(&format!("mov ecx, {}", len));                          // fragment byte length
    emit_copy_loop_x86_64(emitter, name);
}

/// Emits an x86_64 decimal rendering of `value_reg` appended at the cursor in `rbx`.
fn emit_copy_number_x86_64(emitter: &mut Emitter, name: &str, value_reg: &str) {
    emitter.instruction(&format!("mov rdi, {}", value_reg));                    // count to render
    emitter.instruction("lea rsi, [rsp + 128]");                                // 21-byte digit window inside the helper frame
    emitter.instruction("call __rt_itoa_into");                                 // rax = digits, rdx = digit count
    emitter.instruction("mov rsi, rax");                                        // copy source = rendered digits
    emitter.instruction("mov rcx, rdx");                                        // copy length = digit count
    emit_copy_loop_x86_64(emitter, name);
}

/// Emits an x86_64 loop copying `rcx` bytes from `rsi` to the cursor in `rbx`.
fn emit_copy_loop_x86_64(emitter: &mut Emitter, name: &str) {
    emitter.label(&format!("__rt_sprintf_argcount_{}_copy_x64", name));
    emitter.instruction("test rcx, rcx");                                       // any fragment bytes left?
    emitter.instruction(&format!("jz __rt_sprintf_argcount_{}_done_x64", name)); // no → fragment copied
    emitter.instruction("mov al, BYTE PTR [rsi]");                              // load the next fragment byte
    emitter.instruction("mov BYTE PTR [rbx], al");                              // append it to the message
    emitter.instruction("add rsi, 1");                                          // advance the source
    emitter.instruction("add rbx, 1");                                          // advance the message cursor
    emitter.instruction("sub rcx, 1");                                          // one byte fewer to copy
    emitter.instruction(&format!("jmp __rt_sprintf_argcount_{}_copy_x64", name)); // keep copying
    emitter.label(&format!("__rt_sprintf_argcount_{}_done_x64", name));
}
