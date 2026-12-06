//! Purpose:
//! Stores mbregex captures and owned query arrays in a selected native associative array.
//!
//! Called from:
//! - The mbstring runtime emitter and focused native construction tests.
//!
//! Key details:
//! - Lifetime pins preserve the selected array without ordinary copy-on-write separation.
//! - Destruction is protected and the selected key is looked up again after callbacks.
//! - Owner guards coordinate same-key set/unset and nested capture replacement during destruction.
//! - Reference adapters select or promote each destination before entering this hash-only writer.

use crate::codegen_support::{emit::Emitter, platform::Arch};
use elephc_memoir::values::hash_write_guard;

#[cfg(test)]
pub(super) mod tests;

const NAME: &str = "__rt_mbstring_capture_hash_store";

/// Emits a C store callback with unused context, selected hash, key descriptor, and value descriptor.
/// Descriptors remain borrowed; string bytes are persisted. Guards track set/unset and nested
/// capture writes to the selected key. A replacement owner is consumed before the final capture
/// is installed. Returns zero or a pending-throwable status after completing the write.
/// The caller validates nonnull descriptors, integer/string keys, and string/false values.
/// The query-only alias accepts tag five and transfers one owned native hash payload;
/// its descriptor and key bytes stay borrowed. Both entries share guarded replacement.
pub(super) fn emit(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    emitter.label_global("__rt_mbstring_query_hash_store_array");
    emitter.label_global(NAME);
    if arm {
        emitter.instruction("sub sp, sp, #128");                                // reserve capture ownership, pending state, and linkage
        emitter.instruction("stp x29, x30, [sp, #112]");                        // retain the caller across native callbacks
        emitter.instruction("add x29, sp, #112");                               // establish an aligned construction frame
        emitter.instruction("str x1, [sp]");                                    // retain the selected stable hash header
        elephc_memoir::layout::emit_load_mixed_tag(emitter, "x9", "x2");
        elephc_memoir::layout::emit_load_mixed_pair(emitter, "x10", "x11", "x2");
        emitter.instruction("cmp x9, #0");                                      // distinguish integer keys from named captures
        emitter.instruction("mov x12, #-1");                                    // prepare the runtime integer-key sentinel
        emitter.instruction("csel x11, x12, x11, eq");                          // preserve exact integer and binary string key identities
        emitter.instruction("stp x10, x11, [sp, #8]");                          // retain key bytes or integer payload across callbacks
        elephc_memoir::layout::emit_load_mixed_tag(emitter, "x9", "x3");
        elephc_memoir::layout::emit_load_mixed_pair(emitter, "x10", "x11", "x3");
        emitter.instruction("stp x10, x11, [sp, #24]");                         // retain the borrowed value before acquiring ownership
        emitter.instruction("str x9, [sp, #40]");                               // retain the string or false value tag
        emitter.instruction("str xzr, [sp, #48]");                              // initialize this write's pending-exception flag
        emitter.instruction("mov x0, x1");                                      // pin exactly the array selected before any destructor
    } else {
        emitter.instruction("push rbp");                                        // preserve linkage and align the nested native calls
        emitter.instruction("mov rbp, rsp");                                    // establish the construction frame
        emitter.instruction("sub rsp, 112");                                    // reserve capture ownership and pending state
        emitter.instruction("mov QWORD PTR [rsp], rsi");                        // retain the selected stable hash header
        elephc_memoir::layout::emit_load_mixed_low(emitter, "r10", "rdx");
        emitter.instruction("mov QWORD PTR [rsp + 8], r10");                    // retain the key across value persistence
        elephc_memoir::layout::emit_load_mixed_high(emitter, "r10", "rdx");
        emitter.instruction("mov r11, -1");                                     // prepare the runtime integer-key sentinel
        elephc_memoir::layout::emit_load_mixed_tag(emitter, "r9", "rdx");
        emitter.instruction("cmp r9, 0");                                       // recognize a normalized integer key
        emitter.instruction("cmove r10, r11");                                  // keep integer keys distinct from numeric strings
        emitter.instruction("mov QWORD PTR [rsp + 16], r10");                   // retain the normalized key high word
        elephc_memoir::layout::emit_load_mixed_low(emitter, "r10", "rcx");
        emitter.instruction("mov QWORD PTR [rsp + 24], r10");                   // retain the value before ownership acquisition
        elephc_memoir::layout::emit_load_mixed_high(emitter, "r10", "rcx");
        emitter.instruction("mov QWORD PTR [rsp + 32], r10");                   // retain the exact string length
        elephc_memoir::layout::emit_load_mixed_tag(emitter, "r10", "rcx");
        emitter.instruction("mov QWORD PTR [rsp + 40], r10");                   // retain the per-entry tag across callbacks
        emitter.instruction("mov QWORD PTR [rsp + 48], 0");                     // initialize this write's pending-exception flag
        emitter.instruction("mov rdi, rsi");                                    // pin exactly the array selected before any destructor
    }
    hash_write_guard::emit_pinned_entry_store(emitter, NAME);
    if arm {
        emitter.instruction("ldr x0, [sp, #48]");                               // report whether any protected release left a throwable pending
        emitter.instruction("lsl x0, x0, #1");                                  // map the pending flag to the shared status value two
        emitter.instruction("ldp x29, x30, [sp, #112]");                        // restore caller linkage after all owners have transferred
        emitter.instruction("add sp, sp, #128");                                // release construction-local storage
    } else {
        emitter.instruction("mov rax, QWORD PTR [rsp + 48]");                   // report whether any protected release left a throwable pending
        emitter.instruction("shl eax, 1");                                      // map the pending flag to the shared status value two
        emitter.instruction("add rsp, 112");                                    // release construction-local storage
        emitter.instruction("pop rbp");                                         // restore caller linkage after every callback returned
    }
    emitter.instruction("ret");                                                 // return after completing the write even when destruction threw
}
