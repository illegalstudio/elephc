//! Purpose:
//! Removes an mb_parse_str root entry before executing its destructor-visible cleanup.
//!
//! Called from:
//! - The mbstring runtime emitter and focused native query storage tests.
//!
//! Key details:
//! - A lifetime pin preserves the selected hash without separating exposed root copies.
//! - Unlinking completes before callbacks; reentrant replacement entries remain intact.
//! - Guard claims avoid releasing a value already borrowed by an active construction destructor.

use crate::codegen_support::{emit::Emitter, platform::Arch};

#[cfg(test)]
mod tests;

const NAME: &str = "__rt_mbstring_query_hash_remove";

/// Emits C3 context/hash/normalized-key removal, returning zero or a contained pending status two.
/// The caller borrows a valid hash and integer/string descriptor through the complete callback.
pub(super) fn emit(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    emitter.label_global(NAME);
    // -- preserve the selected root and normalized borrowed key --
    if arm {
        emitter.instruction("sub sp, sp, #96");                                 // retain selected storage, removed ownership, pending state, and linkage
        emitter.instruction("stp x29, x30, [sp, #80]");                         // preserve the caller across destructor callbacks
        emitter.instruction("add x29, sp, #80");                                // establish the removal frame
        emitter.instruction("str x1, [sp]");                                    // retain exactly the selected root hash
        elephc_memoir::layout::emit_load_mixed_tag(emitter, "x9", "x2");
        elephc_memoir::layout::emit_load_mixed_pair(emitter, "x10", "x11", "x2");
        emitter.instruction("cmp x9, #0");                                      // integer keys use an inline signed payload
        emitter.instruction("mov x12, #-1");                                    // prepare the integer-key length sentinel
        emitter.instruction("csel x11, x12, x11, eq");                          // preserve normalized integer and binary-string identity
        emitter.instruction("stp x10, x11, [sp, #8]");                          // keep query-owned key bytes stable across lookup
        emitter.instruction("str xzr, [sp, #48]");                              // initialize the contained pending-exception flag
        emitter.instruction("mov x0, x1");                                      // pin the selected hash without introducing a PHP value owner
    } else {
        emitter.instruction("push rbp");                                        // preserve linkage and align nested native calls
        emitter.instruction("mov rbp, rsp");                                    // establish the removal frame
        emitter.instruction("sub rsp, 80");                                     // retain selected storage, removed owners, and pending state
        emitter.instruction("mov QWORD PTR [rsp], rsi");                        // retain exactly the selected root hash
        elephc_memoir::layout::emit_load_mixed_low(emitter, "r10", "rdx");
        emitter.instruction("mov QWORD PTR [rsp + 8], r10");                    // retain query-owned key bytes or the signed integer
        elephc_memoir::layout::emit_load_mixed_high(emitter, "r10", "rdx");
        emitter.instruction("mov r11, -1");                                     // prepare the integer-key sentinel
        elephc_memoir::layout::emit_load_mixed_tag(emitter, "r9", "rdx");
        emitter.instruction("cmp r9, 0");                                       // distinguish normalized integers from strings
        emitter.instruction("cmove r10, r11");                                  // retain exact integer or binary-string identity
        emitter.instruction("mov QWORD PTR [rsp + 16], r10");                   // preserve normalized key metadata
        emitter.instruction("mov QWORD PTR [rsp + 48], 0");                     // initialize the contained pending flag
        emitter.instruction("mov rdi, rsi");                                    // pin the selected hash without ordinary COW separation
    }
    elephc_memoir::values::hash_unset::emit_pinned_entry_removal(emitter, NAME);
    if arm {
        emitter.instruction("ldr x0, [sp, #48]");                               // retain any throwable produced after the completed removal
        emitter.instruction("lsl x0, x0, #1");                                  // map the pending flag to shared callback status two
        emitter.instruction("ldp x29, x30, [sp, #80]");                         // restore caller linkage after all detached owners are retired
        emitter.instruction("add sp, sp, #96");                                 // release the removal frame
    } else {
        emitter.instruction("mov rax, QWORD PTR [rsp + 48]");                   // retain any throwable produced after completed mutation
        emitter.instruction("shl eax, 1");                                      // map the pending flag to shared callback status two
        emitter.instruction("leave");                                           // restore the caller and retire removal storage
    }
    emitter.instruction("ret");                                                 // return without touching any entry created by a reentrant destructor
}
