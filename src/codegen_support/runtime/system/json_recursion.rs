//! Purpose:
//! Emits JSON encoder recursion-guard runtime helpers.
//! Tracks active containers through a linked chain of records stored in encoder frames.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - Each container encoder keeps a two-word record (identity, previous head) on its own stack.
//! - A nested `json_encode()` resets the global head; `jsonSerialize()` restores its owner record.
//! - `__rt_json_recursion_found` records `JSON_ERROR_RECURSION` and returns the JSON null slice,
//!   suppressing the throw when `JSON_PARTIAL_OUTPUT_ON_ERROR` is active.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the recursion enter/leave/found helpers for the selected target.
pub(crate) fn emit_json_recursion_helpers(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
        return;
    }
    emit_aarch64(emitter);
}

/// Emits the AArch64 recursion helpers.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: json_recursion_enter ---");
    emitter.label_global("__rt_json_recursion_enter");
    // Input: x0 = container identity, x1 = record address (two words on the caller frame).
    // Output: x2 = 0 when pushed, 1 when the identity is already active.
    abi::emit_symbol_address(emitter, "x10", "_json_seen_head");
    emitter.instruction("ldr x9, [x10]");                                       // start at the current active-record head
    emitter.label("__rt_json_recursion_enter_loop");
    emitter.instruction("cbz x9, __rt_json_recursion_enter_push");              // null previous pointer ends the chain
    emitter.instruction("ldr x11, [x9]");                                       // load the active record's container identity
    emitter.instruction("cmp x11, x0");                                         // is this container already being encoded?
    emitter.instruction("b.eq __rt_json_recursion_enter_hit");                  // duplicate identity means recursion
    emitter.instruction("ldr x9, [x9, #8]");                                    // follow the record's previous-head link
    emitter.instruction("b __rt_json_recursion_enter_loop");                    // keep scanning active containers
    emitter.label("__rt_json_recursion_enter_push");
    emitter.instruction("str x0, [x1]");                                        // publish this frame's container identity
    emitter.instruction("ldr x11, [x10]");                                      // reload the original active head after the scan
    emitter.instruction("str x11, [x1, #8]");                                   // link the record to the previous active head
    emitter.instruction("str x1, [x10]");                                       // make this record the new active head
    emitter.instruction("mov x2, #0");                                          // report a successful push
    emitter.instruction("ret");                                                 // return to the container encoder
    emitter.label("__rt_json_recursion_enter_hit");
    emitter.instruction("mov x2, #1");                                          // report the recursion collision
    emitter.instruction("ret");                                                 // return without modifying the chain

    emitter.blank();
    emitter.comment("--- runtime: json_recursion_found ---");
    emitter.label_global("__rt_json_recursion_found");
    // No frame is active: tail-called by a container encoder that detected recursion.
    abi::emit_load_symbol_to_reg(emitter, "x9", "_json_active_flags", 0);
    emitter.instruction("tst x9, #512");                                        // is JSON_PARTIAL_OUTPUT_ON_ERROR active?
    emitter.instruction("b.ne __rt_json_recursion_found_partial");              // partial output records the error without throwing
    emitter.instruction("sub sp, sp, #16");                                     // reserve a call frame for the throw helper
    emitter.instruction("stp x29, x30, [sp]");                                  // preserve the caller frame and return address
    emitter.instruction("mov x0, #6");                                          // JSON_ERROR_RECURSION = 6
    emitter.instruction("bl __rt_json_throw_error");                            // record the error and throw when requested
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore the caller frame and return address
    emitter.instruction("add sp, sp, #16");                                     // release the throw helper's call frame
    emitter.instruction("b __rt_json_encode_null");                             // return the JSON null slice for the wrapper
    emitter.label("__rt_json_recursion_found_partial");
    abi::emit_symbol_address(emitter, "x10", "_json_last_error");
    emitter.instruction("mov x9, #6");                                          // JSON_ERROR_RECURSION = 6
    emitter.instruction("str x9, [x10]");                                       // record the error even under partial output
    emitter.instruction("b __rt_json_encode_null");                             // return the JSON null slice for the partial result
}

/// Emits the x86_64 recursion helpers using the codebase's internal register conventions.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: json_recursion_enter ---");
    emitter.label_global("__rt_json_recursion_enter");
    // Input: rax = container identity, rdi = record address (two words on the caller frame).
    // Output: rcx = 0 when pushed, 1 when the identity is already active.
    abi::emit_symbol_address(emitter, "r10", "_json_seen_head");
    emitter.instruction("mov r10, QWORD PTR [r10]");                            // start at the current active-record head
    emitter.label("__rt_json_recursion_enter_loop");
    emitter.instruction("test r10, r10");                                       // null previous pointer ends the chain
    emitter.instruction("jz __rt_json_recursion_enter_push");                   // push this frame's record
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // load the active record's container identity
    emitter.instruction("cmp r11, rax");                                        // is this container already being encoded?
    emitter.instruction("je __rt_json_recursion_enter_hit");                    // duplicate identity means recursion
    emitter.instruction("mov r10, QWORD PTR [r10 + 8]");                        // follow the record's previous-head link
    emitter.instruction("jmp __rt_json_recursion_enter_loop");                  // keep scanning active containers
    emitter.label("__rt_json_recursion_enter_push");
    emitter.instruction("mov QWORD PTR [rdi], rax");                            // publish this frame's container identity
    abi::emit_symbol_address(emitter, "r11", "_json_seen_head");
    emitter.instruction("mov r10, QWORD PTR [r11]");                            // reload the original active head after the scan
    emitter.instruction("mov QWORD PTR [rdi + 8], r10");                        // link the record to the previous active head
    emitter.instruction("mov QWORD PTR [r11], rdi");                            // make this record the new active head
    emitter.instruction("xor ecx, ecx");                                        // report a successful push
    emitter.instruction("ret");                                                 // return to the container encoder
    emitter.label("__rt_json_recursion_enter_hit");
    emitter.instruction("mov ecx, 1");                                          // report the recursion collision
    emitter.instruction("ret");                                                 // return without modifying the chain

    emitter.blank();
    emitter.comment("--- runtime: json_recursion_found ---");
    emitter.label_global("__rt_json_recursion_found");
    // No frame is active: tail-called by a container encoder that detected recursion.
    abi::emit_load_symbol_to_reg(emitter, "r10", "_json_active_flags", 0);
    emitter.instruction("test r10, 512");                                       // is JSON_PARTIAL_OUTPUT_ON_ERROR active?
    emitter.instruction("jnz __rt_json_recursion_found_partial");               // partial output records the error without throwing
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer for alignment
    emitter.instruction("mov rbp, rsp");                                        // establish a stable call frame
    emitter.instruction("mov rax, 6");                                          // JSON_ERROR_RECURSION = 6
    emitter.instruction("call __rt_json_throw_error");                          // record the error and throw when requested
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_json_encode_null");                           // return the JSON null slice for the wrapper
    emitter.label("__rt_json_recursion_found_partial");
    abi::emit_symbol_address(emitter, "r10", "_json_last_error");
    emitter.instruction("mov r11, 6");                                          // JSON_ERROR_RECURSION = 6
    emitter.instruction("mov QWORD PTR [r10], r11");                            // record the error even under partial output
    emitter.instruction("jmp __rt_json_encode_null");                           // return the JSON null slice for the partial result
}
