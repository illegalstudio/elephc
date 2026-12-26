//! Purpose:
//! Opens and publishes the bounded scratch window for formatted output.
//!
//! Called from:
//! - Both native sprintf emitters.
//!
//! Key details:
//! - The partial write cursor can be published before a reentrant conversion.

use crate::{abi, Emitter};

/// Initializes the output pointer, cursor and exclusive scratch bound.
pub fn emit_open_aarch64(emitter: &mut impl Emitter) {
    super::concat_cursor::emit_cursor_address(emitter, "x25");
    emitter.instruction("ldr x8, [x25]");                                       // current concat-buffer write offset
    super::concat_cursor::emit_base_address(emitter, "x7");
    emitter.instruction("add x23, x7, x8");                                     // write cursor = buffer base + offset
    emitter.instruction("mov x24, x23");                                        // remember where this result starts
    abi::emit_load_int_immediate(emitter, "x9", emitter.concat_capacity() as i64); // total concat-buffer capacity in bytes
    emitter.instruction("add x9, x7, x9");                                      // one-past-the-end address of the concat buffer
    emitter.instruction("str x9, [sp, #144]");                                  // publish the hard write limit for every copy below
}

/// Commits the exact end of the formatted output.
pub fn emit_finish_aarch64(emitter: &mut impl Emitter) {
    super::concat_cursor::emit_base_address(emitter, "x8");
    emitter.instruction("sub x8, x23, x8");                                     // derive the absolute cursor after nested concat-producing conversions
    emitter.instruction("str x8, [x25]");                                       // publish the exact new write offset without double-counting
}

/// Publishes the partial prefix before calling a nested producer.
pub fn emit_partial_aarch64(emitter: &mut impl Emitter) {
    super::concat_cursor::emit_base_address(emitter, "x9");
    emitter.instruction("sub x10, x23, x9");                                    // publish bytes already written before a nested __toString call
    emitter.instruction("str x10, [x25]");                                      // make nested concat users start after the partial sprintf result
}

/// Initializes the output pointer, cursor and exclusive scratch bound.
pub fn emit_open_x86_64(emitter: &mut impl Emitter) {
    super::concat_cursor::emit_cursor_address(emitter, "r10");
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // current concat-buffer write offset
    super::concat_cursor::emit_base_address(emitter, "rcx");
    emitter.instruction("lea rbx, [rcx + r11]");                                // write cursor = buffer base + offset
    emitter.instruction("mov QWORD PTR [rbp - 48], rbx");                       // remember where this result starts
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // remember the concat-offset symbol address
    abi::emit_load_int_immediate(emitter, "r11", emitter.concat_capacity() as i64); // load the shared scratch capacity
    emitter.instruction("add rcx, r11");                                        // one-past-the-end address of the concat buffer
    emitter.instruction("mov QWORD PTR [rbp - 120], rcx");                      // publish the hard write limit for every copy below
}

/// Commits the exact end of the formatted output.
pub fn emit_finish_x86_64(emitter: &mut impl Emitter) {
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // concat-offset symbol address
    super::concat_cursor::emit_base_address(emitter, "r11");
    emitter.instruction("sub rbx, r11");                                        // derive the absolute cursor after nested concat-producing conversions
    emitter.instruction("mov QWORD PTR [r10], rbx");                            // publish the exact new write offset without double-counting
}

/// Publishes the partial prefix before calling a nested producer.
pub fn emit_partial_x86_64(emitter: &mut impl Emitter) {
    super::concat_cursor::emit_base_address(emitter, "r9");
    emitter.instruction("mov rax, rbx");                                        // copy the partial-result write cursor
    emitter.instruction("sub rax, r9");                                         // compute bytes already written before nested __toString
    emitter.instruction("mov r9, QWORD PTR [rbp - 56]");                        // reload the address of the global concat offset
    emitter.instruction("mov QWORD PTR [r9], rax");                             // make nested concat users start after the partial result
}

/// Branches to the overflow handler when the next byte is outside the scratch window.
pub fn emit_require_literal_room(emitter: &mut impl Emitter, overflow: &str) {
    if emitter.arch() == crate::Arch::AArch64 {
        emitter.instruction("ldr x9, [sp, #144]");                              // reload the concat-buffer write limit
        emitter.instruction("cmp x23, x9");                                     // would this literal byte land outside the arena?
        emitter.instruction(&format!("b.hs {overflow}"));                       // yes → controlled fatal instead of an overrun
    } else {
        emitter.instruction("mov r9, QWORD PTR [rbp - 120]");                   // reload the concat-buffer write limit
        emitter.instruction("cmp rbx, r9");                                     // would this literal byte land outside the arena?
        emitter.instruction(&format!("jae {overflow}"));                        // yes → controlled fatal instead of an overrun
    }
}

/// Computes a formatted field end and checks it against the exclusive scratch bound.
pub fn emit_require_field_room(emitter: &mut impl Emitter, overflow: &str) {
    if emitter.arch() == crate::Arch::AArch64 {
        emitter.instruction("add x13, x13, x23");                               // address just past the emitted bytes
        emitter.instruction("ldr x15, [sp, #144]");                             // concat-buffer write limit
        emitter.instruction("cmp x13, x15");                                    // would the conversion leave the arena?
        emitter.instruction(&format!("b.hi {overflow}"));                       // yes → controlled fatal instead of an overrun
    } else {
        emitter.instruction("add rdx, rbx");                                    // address just past the emitted bytes
        emitter.instruction("cmp rdx, QWORD PTR [rbp - 120]");                  // would the conversion leave the arena?
        emitter.instruction(&format!("ja {overflow}"));                         // yes → controlled fatal instead of an overrun
    }
}

/// Moves an overlapping body before padding can overwrite the source bytes.
/// The source/length are `x3`/`x4`, the full destination range is `x23`..`x15`, and `x13` holds the selected body destination.
pub fn emit_relocate_overlapping_field_aarch64(emitter: &mut impl Emitter) {
    emitter.instruction("cmp x3, x13");                                         // is the body already at its final destination?
    emitter.instruction("b.eq __rt_sprintf_overlap_done");                      // yes → no relocation is needed
    emitter.instruction("add x14, x3, x4");                                     // one-past-the-end source address
    emitter.instruction("cmp x14, x23");                                        // does the source finish before the complete output starts?
    emitter.instruction("b.ls __rt_sprintf_overlap_done");                      // yes → ordinary forward copy cannot clobber it
    emitter.instruction("cmp x15, x3");                                         // does the complete padded output finish before the source starts?
    emitter.instruction("b.ls __rt_sprintf_overlap_done");                      // yes → the ranges do not overlap
    emitter.instruction("cmp x13, x3");                                         // which direction makes this memmove safe?
    emitter.instruction("b.lo __rt_sprintf_overlap_forward");                   // lower destination copies from the beginning
    emitter.instruction("mov x5, x4");                                          // backward-copy byte count
    emitter.label("__rt_sprintf_overlap_backward");
    emitter.instruction("cbz x5, __rt_sprintf_overlap_moved");                  // every overlapping byte has reached its final slot
    emitter.instruction("sub x5, x5, #1");                                      // walk both ranges from their final byte
    emitter.instruction("ldrb w12, [x3, x5]");                                  // load before a higher destination can overwrite the source
    emitter.instruction("strb w12, [x13, x5]");                                 // place the byte at its final body position
    emitter.instruction("b __rt_sprintf_overlap_backward");                     // continue toward the start of the body
    emitter.label("__rt_sprintf_overlap_forward");
    emitter.instruction("mov x5, #0");                                          // forward-copy byte index
    emitter.label("__rt_sprintf_overlap_forward_loop");
    emitter.instruction("cmp x5, x4");                                          // copied the whole overlapping body?
    emitter.instruction("b.hs __rt_sprintf_overlap_moved");                     // yes → publish the relocated source
    emitter.instruction("ldrb w12, [x3, x5]");                                  // read the next byte before the lower destination touches it
    emitter.instruction("strb w12, [x13, x5]");                                 // place the byte at its final body position
    emitter.instruction("add x5, x5, #1");                                      // advance through the body
    emitter.instruction("b __rt_sprintf_overlap_forward_loop");                 // keep copying toward the end
    emitter.label("__rt_sprintf_overlap_moved");
    emitter.instruction("mov x3, x13");                                         // subsequent padding/copy reads from the safe final location
    emitter.label("__rt_sprintf_overlap_done");
}

/// Moves an overlapping body before padding can overwrite the source bytes.
/// The source/length are `r10`/`r11`, the full destination range is `rbx`..`r8`, and `rdx` holds the selected body destination.
pub fn emit_relocate_overlapping_field_x86_64(emitter: &mut impl Emitter) {
    emitter.instruction("cmp r10, rdx");                                        // is the body already at its final destination?
    emitter.instruction("je __rt_sprintf_overlap_done_x64");                    // yes → no relocation is needed
    emitter.instruction("lea rax, [r10 + r11]");                                // one-past-the-end source address
    emitter.instruction("cmp rax, rbx");                                        // does the source finish before the complete output starts?
    emitter.instruction("jbe __rt_sprintf_overlap_done_x64");                   // yes → ordinary forward copy cannot clobber it
    emitter.instruction("cmp r8, r10");                                         // does the complete padded output finish before the source starts?
    emitter.instruction("jbe __rt_sprintf_overlap_done_x64");                   // yes → the ranges do not overlap
    emitter.instruction("cmp rdx, r10");                                        // which direction makes this memmove safe?
    emitter.instruction("jb __rt_sprintf_overlap_forward_x64");                 // lower destination copies from the beginning
    emitter.instruction("mov rsi, r11");                                        // backward-copy byte count
    emitter.label("__rt_sprintf_overlap_backward_x64");
    emitter.instruction("test rsi, rsi");                                       // every overlapping byte has reached its final slot?
    emitter.instruction("jz __rt_sprintf_overlap_moved_x64");                   // yes → publish the relocated source
    emitter.instruction("sub rsi, 1");                                          // walk both ranges from their final byte
    emitter.instruction("movzx edi, BYTE PTR [r10 + rsi]");                     // load before a higher destination can overwrite the source
    emitter.instruction("mov BYTE PTR [rdx + rsi], dil");                       // place the byte at its final body position
    emitter.instruction("jmp __rt_sprintf_overlap_backward_x64");               // continue toward the start of the body
    emitter.label("__rt_sprintf_overlap_forward_x64");
    emitter.instruction("xor esi, esi");                                        // forward-copy byte index
    emitter.label("__rt_sprintf_overlap_forward_loop_x64");
    emitter.instruction("cmp rsi, r11");                                        // copied the whole overlapping body?
    emitter.instruction("jae __rt_sprintf_overlap_moved_x64");                  // yes → publish the relocated source
    emitter.instruction("movzx edi, BYTE PTR [r10 + rsi]");                     // read the next byte before the lower destination touches it
    emitter.instruction("mov BYTE PTR [rdx + rsi], dil");                       // place the byte at its final body position
    emitter.instruction("add rsi, 1");                                          // advance through the body
    emitter.instruction("jmp __rt_sprintf_overlap_forward_loop_x64");           // keep copying toward the end
    emitter.label("__rt_sprintf_overlap_moved_x64");
    emitter.instruction("mov r10, rdx");                                        // subsequent padding/copy reads from the safe final location
    emitter.label("__rt_sprintf_overlap_done_x64");
}
