//! Purpose:
//! Emits `__rt_array_reference_id`, which identifies the PHP reference set an array element
//! belongs to for `ReflectionReference`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The element is selected by insertion-order position, so the helper never hashes a key.
//! - A LEAF routine: it only reads, and the returned word is an identity, never an owner.
//! - A managed cell held by this element alone is an ordinary value to PHP and answers 0.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::arrays::hash_layout;

use super::array_internal_pointer::{emit_normalize_aarch64, emit_normalize_x86_64};

/// array_reference_id: identify the reference cell behind an array element.
/// Input:  x0 / rdi = container pointer (indexed array, hash, or boxed mixed cell)
///         x1 / rsi = insertion-order position of the element, already bounds-checked
/// Output: x0 / rax = address of the shared cell, or 0 when the element is no reference
pub fn emit_array_reference_id(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
    } else {
        emit_aarch64(emitter);
    }
}

/// Implements the lookup with the AArch64 calling convention.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_reference_id ---");
    emitter.label_global("__rt_array_reference_id");
    emit_normalize_aarch64(emitter, "__rt_arefid", "__rt_arefid_none");
    emitter.instruction("cmp x1, x11");                                         // is the position past the live elements?
    emitter.instruction("b.hs __rt_arefid_none");                               // an absent element is no reference
    emitter.instruction("cmp x12, #3");                                         // is the container an associative hash?
    emitter.instruction("b.eq __rt_arefid_hash");                               // hashes keep the marker in the entry tag
    // -- indexed storage: only boxed slots can hold a reference marker --
    emitter.instruction("ldr x9, [x0, #-8]");                                   // load the packed storage metadata
    emitter.instruction("ubfx x9, x9, #8, #7");                                 // isolate the element value type
    emitter.instruction("cmp x9, #7");                                          // are the slots boxed Mixed pointers?
    emitter.instruction("b.ne __rt_arefid_none");                               // concrete slots never join a reference set
    emitter.instruction("add x9, x0, #24");                                     // skip the array header
    emitter.instruction("ldr x0, [x9, x1, lsl #3]");                            // load the element box
    emitter.instruction("b __rt_arefid_box");                                   // inspect the marker inside the box
    // -- hash storage: walk the insertion-order chain to the element --
    emitter.label("__rt_arefid_hash");
    emitter.instruction("ldr x9, [x0, #24]");                                   // x9 = insertion-order head slot index
    emitter.label("__rt_arefid_walk");
    emitter.instruction("cmn x9, #1");                                          // did the chain end early?
    emitter.instruction("b.eq __rt_arefid_none");                               // an inconsistent chain has no such element
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x9");
    emitter.instruction("cbz x1, __rt_arefid_entry");                           // the requested position is reached
    emitter.instruction("sub x1, x1, #1");                                      // count one element off
    emitter.instruction("ldr x9, [x10, #56]");                                  // follow the insertion-order link
    emitter.instruction("b __rt_arefid_walk");                                  // continue towards the requested position
    emitter.label("__rt_arefid_entry");
    emitter.instruction("ldr x0, [x10, #24]");                                  // load the entry payload word
    emitter.instruction("ldr x9, [x10, #40]");                                  // load the entry value tag
    emitter.instruction("cmp x9, #11");                                         // does the entry store a managed reference cell?
    emitter.instruction("b.eq __rt_arefid_cell");                               // its address identifies the reference set
    emitter.instruction("cmp x9, #7");                                          // does the entry store a boxed value?
    emitter.instruction("b.ne __rt_arefid_none");                               // concrete payloads are ordinary values
    emitter.label("__rt_arefid_box");
    emitter.instruction("cbz x0, __rt_arefid_none");                            // an empty slot is an ordinary null
    emitter.instruction("ldr x9, [x0]");                                        // load the box tag
    emitter.instruction("cmp x9, #11");                                         // does the box point at referenced storage?
    emitter.instruction("b.eq __rt_arefid_marker");                             // that storage identifies the reference set
    emitter.instruction("cmp x9, #7");                                          // is the box a persistent reference wrapper?
    emitter.instruction("b.ne __rt_arefid_none");                               // any other box is an ordinary value
    emitter.instruction("ldr x9, [x0, #16]");                                   // load the wrapper's reference marker
    emitter.instruction("cmp x9, #1");                                          // is the wrapper really a reference?
    emitter.instruction("b.ne __rt_arefid_none");                               // a plain nested box is an ordinary value
    emitter.label("__rt_arefid_cell");
    emitter.instruction("ldr w9, [x0, #-12]");                                  // read the cell's owner count
    emitter.instruction("cmp w9, #1");                                          // does this element own the cell alone?
    emitter.instruction("b.eq __rt_arefid_none");                               // PHP treats a sole reference as a value
    emitter.instruction("ret");                                                 // return the cell address
    emitter.label("__rt_arefid_marker");
    emitter.instruction("ldr x0, [x0, #8]");                                    // return the referenced storage address
    emitter.instruction("ret");                                                 // hand the identity to the caller
    emitter.label("__rt_arefid_none");
    emitter.instruction("mov x0, #0");                                          // the element belongs to no reference set
    emitter.instruction("ret");                                                 // report an ordinary value
}

/// Implements the lookup with the System V x86_64 calling convention.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_reference_id ---");
    emitter.label_global("__rt_array_reference_id");
    emit_normalize_x86_64(emitter, "__rt_arefid", "__rt_arefid_none");
    emitter.instruction("cmp rsi, r11");                                        // is the position past the live elements?
    emitter.instruction("jae __rt_arefid_none");                                // an absent element is no reference
    emitter.instruction("movzx eax, BYTE PTR [rdi - 8]");                       // reload the low-byte heap kind
    emitter.instruction("cmp eax, 3");                                          // is the container an associative hash?
    emitter.instruction("je __rt_arefid_hash");                                 // hashes keep the marker in the entry tag
    // -- indexed storage: only boxed slots can hold a reference marker --
    emitter.instruction("movzx eax, BYTE PTR [rdi - 7]");                       // load the element value type byte
    emitter.instruction("and eax, 127");                                        // drop the metadata bit above the type
    emitter.instruction("cmp eax, 7");                                          // are the slots boxed Mixed pointers?
    emitter.instruction("jne __rt_arefid_none");                                // concrete slots never join a reference set
    emitter.instruction("mov rax, QWORD PTR [rdi + rsi * 8 + 24]");             // load the element box
    emitter.instruction("jmp __rt_arefid_box");                                 // inspect the marker inside the box
    // -- hash storage: walk the insertion-order chain to the element --
    emitter.label("__rt_arefid_hash");
    emitter.instruction("mov rax, QWORD PTR [rdi + 24]");                       // rax = insertion-order head slot index
    emitter.label("__rt_arefid_walk");
    emitter.instruction("cmp rax, -1");                                         // did the chain end early?
    emitter.instruction("je __rt_arefid_none");                                 // an inconsistent chain has no such element
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rax");
    emitter.instruction("test rsi, rsi");                                       // is the requested position reached?
    emitter.instruction("je __rt_arefid_entry");                                // read the selected entry
    emitter.instruction("sub rsi, 1");                                          // count one element off
    emitter.instruction("mov rax, QWORD PTR [r10 + 56]");                       // follow the insertion-order link
    emitter.instruction("jmp __rt_arefid_walk");                                // continue towards the requested position
    emitter.label("__rt_arefid_entry");
    emitter.instruction("mov rax, QWORD PTR [r10 + 24]");                       // load the entry payload word
    emitter.instruction("mov r11, QWORD PTR [r10 + 40]");                       // load the entry value tag
    emitter.instruction("cmp r11, 11");                                         // does the entry store a managed reference cell?
    emitter.instruction("je __rt_arefid_cell");                                 // its address identifies the reference set
    emitter.instruction("cmp r11, 7");                                          // does the entry store a boxed value?
    emitter.instruction("jne __rt_arefid_none");                                // concrete payloads are ordinary values
    emitter.label("__rt_arefid_box");
    emitter.instruction("test rax, rax");                                       // is the slot empty?
    emitter.instruction("je __rt_arefid_none");                                 // an empty slot is an ordinary null
    emitter.instruction("mov r11, QWORD PTR [rax]");                            // load the box tag
    emitter.instruction("cmp r11, 11");                                         // does the box point at referenced storage?
    emitter.instruction("je __rt_arefid_marker");                               // that storage identifies the reference set
    emitter.instruction("cmp r11, 7");                                          // is the box a persistent reference wrapper?
    emitter.instruction("jne __rt_arefid_none");                                // any other box is an ordinary value
    emitter.instruction("cmp QWORD PTR [rax + 16], 1");                         // is the wrapper really a reference?
    emitter.instruction("jne __rt_arefid_none");                                // a plain nested box is an ordinary value
    emitter.label("__rt_arefid_cell");
    emitter.instruction("cmp DWORD PTR [rax - 12], 1");                         // does this element own the cell alone?
    emitter.instruction("je __rt_arefid_none");                                 // PHP treats a sole reference as a value
    emitter.instruction("ret");                                                 // return the cell address
    emitter.label("__rt_arefid_marker");
    emitter.instruction("mov rax, QWORD PTR [rax + 8]");                        // return the referenced storage address
    emitter.instruction("ret");                                                 // hand the identity to the caller
    emitter.label("__rt_arefid_none");
    emitter.instruction("xor eax, eax");                                        // the element belongs to no reference set
    emitter.instruction("ret");                                                 // report an ordinary value
}
