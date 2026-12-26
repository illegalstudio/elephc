//! Purpose:
//! Emits the `__rt_array_shift`, `__rt_array_shift_notempty` runtime helper assembly for array shift.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - The compiler's managed runtime emitter inventory.
//!
//! Key details:
//! - Array helpers operate on runtime array headers and element cells; mutations must respect capacity and COW contracts.

use crate::layout::NULL_SENTINEL;
use crate::{Arch, Emitter};

use super::packed_slots;

/// Emits the `__rt_array_shift` runtime helper that removes and returns the first
/// element of a PHP integer-indexed array.
///
/// ABI on entry (ARM64):
/// - `x0`: pointer to the array header (first field = length, followed by data region)
///
/// ABI on exit:
/// - `x0`: the removed first element value, or 0x7FFFFFFFFFFFFFFE as the null sentinel
///   if the array was empty
///
/// Behavior:
/// - Reads the array length from the header at `[x0]`.
/// - If length is zero, returns the null sentinel immediately.
/// - Otherwise, saves `data[0]`, shifts all remaining elements left by one position,
///   decrements the length in the header, and returns the saved first element.
/// - The array storage capacity is unchanged; only the logical length is decremented.
///
/// Panics: none. All control flow converges at `ret`.
pub fn emit_array_shift(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emit_array_shift_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_shift ---");
    emitter.label_global("__rt_array_shift");

    // -- check if array is empty --
    emitter.instruction("ldr x9, [x0]");                                        // x9 = current array length
    emitter.instruction("cbnz x9, __rt_array_shift_notempty");                  // if length != 0, proceed normally

    // -- empty array: return null sentinel --
    let sentinel = NULL_SENTINEL as u64;
    emitter.instruction(&format!("movz x0, #0x{:X}", sentinel & 0xFFFF));       // load null sentinel bits [15:0]
    emitter.instruction(&format!("movk x0, #0x{:X}, lsl #16", (sentinel >> 16) & 0xFFFF)); // load null sentinel bits [31:16]
    emitter.instruction(&format!("movk x0, #0x{:X}, lsl #32", (sentinel >> 32) & 0xFFFF)); // load null sentinel bits [47:32]
    emitter.instruction(&format!("movk x0, #0x{:X}, lsl #48", (sentinel >> 48) & 0xFFFF)); // load null sentinel bits [63:48] = 0x7FFFFFFFFFFFFFFE
    emitter.instruction("ret");                                                 // return null to caller

    // -- array is not empty, proceed --
    emitter.label("__rt_array_shift_notempty");
    emitter.instruction("add x10, x0, #24");                                    // x10 = base of data region

    // -- save the first element --
    emitter.instruction("ldr x11, [x10]");                                      // x11 = data[0] (element to return)

    // -- shift all elements left by one position --
    emitter.instruction("mov x12, #1");                                         // x12 = src_index = 1

    emitter.label("__rt_array_shift_loop");
    emitter.instruction("cmp x12, x9");                                         // compare src_index with length
    emitter.instruction("b.ge __rt_array_shift_done");                          // if src_index >= length, shifting complete
    emitter.instruction("ldr x13, [x10, x12, lsl #3]");                         // x13 = data[src_index]
    emitter.instruction("sub x14, x12, #1");                                    // x14 = dst_index = src_index - 1
    emitter.instruction("str x13, [x10, x14, lsl #3]");                         // data[dst_index] = data[src_index]
    emitter.instruction("add x12, x12, #1");                                    // src_index += 1
    emitter.instruction("b __rt_array_shift_loop");                             // continue loop

    // -- decrement length and return removed element --
    emitter.label("__rt_array_shift_done");
    emitter.instruction("sub x9, x9, #1");                                      // length -= 1
    emitter.instruction("str x9, [x0]");                                        // write updated length to header
    emitter.instruction("mov x0, x11");                                         // return the removed first element
    emitter.instruction("ret");                                                 // return to caller
}

/// Emits the x86_64 Linux variant of the `__rt_array_shift` runtime helper.
///
/// This is the x86_64 counterpart to `emit_array_shift` for the System V AMD64 ABI.
/// The function follows the same semantics: remove and return the first element,
/// shift remaining elements left, decrement length, or return the null sentinel (0x7FFFFFFFFFFFFFFE)
/// when the array is empty.
///
/// ABI on entry (System V AMD64):
/// - `rdi`: pointer to the array header (first field = length, followed by data region)
///
/// ABI on exit:
/// - `rax`: the removed first element value, or 0x7FFFFFFFFFFFFFFE as the null sentinel
///   if the array was empty
///
/// Uses `r10` for length, `r11` for data region base, `rcx` as the shift loop cursor,
/// and `r8` for the element being shifted.
fn emit_array_shift_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_shift ---");
    emitter.label_global("__rt_array_shift");

    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the current indexed-array length before checking whether the shift operation is empty
    emitter.instruction("test r10, r10");                                       // check whether the indexed array currently stores any live scalar payloads
    emitter.instruction("jnz __rt_array_shift_notempty_x86");                   // continue with the scalar left-shift loop when the indexed array is not empty
    emitter.instruction(&format!("mov rax, 0x{:x}", NULL_SENTINEL));            // materialize the shared null sentinel as the empty-array shift result on x86_64
    emitter.instruction("ret");                                                 // return the null sentinel immediately when array_shift runs on an empty indexed array

    emitter.label("__rt_array_shift_notempty_x86");
    emitter.instruction("lea r11, [rdi + 24]");                                 // compute the first scalar payload slot address in the source indexed array
    emitter.instruction("mov rax, QWORD PTR [r11]");                            // preserve the removed first scalar payload in the x86_64 integer result register
    emitter.instruction("mov rcx, 1");                                          // start the source cursor at the second live scalar payload slot

    emitter.label("__rt_array_shift_loop_x86");
    emitter.instruction("cmp rcx, r10");                                        // compare the shifting source cursor against the original indexed-array length
    emitter.instruction("jge __rt_array_shift_done_x86");                       // finish once every remaining live scalar payload has moved one slot toward the front
    emitter.instruction("mov r8, QWORD PTR [r11 + rcx * 8]");                   // load the next scalar payload that must slide one slot toward the front of the indexed array
    emitter.instruction("mov QWORD PTR [r11 + rcx * 8 - 8], r8");               // store that scalar payload into the previous indexed-array slot to close the removed-element gap
    emitter.instruction("add rcx, 1");                                          // advance the shifting source cursor to the next live scalar payload slot
    emitter.instruction("jmp __rt_array_shift_loop_x86");                       // continue shifting until every trailing scalar payload has moved one slot left

    emitter.label("__rt_array_shift_done_x86");
    emitter.instruction("sub r10, 1");                                          // decrement the indexed-array logical length after removing the first scalar payload
    emitter.instruction("mov QWORD PTR [rdi], r10");                            // persist the decremented indexed-array logical length back into the array header
    emitter.instruction("ret");                                                 // return the removed first scalar payload in rax
}

/// Slides AArch64 indexed-array payloads one slot left after removing the first element.
pub fn emit_array_shift_compact_aarch64(emitter: &mut impl Emitter, pairs: bool, loop_label: &str, done_label: &str) {
    packed_slots::emit_packed_payload_aarch64(emitter, "x10", "x0");
    emitter.instruction("mov x13, #1");                                         // start the source cursor at the second live element
    emitter.label(loop_label);
    emitter.instruction("cmp x13, x9");                                         // compare the source cursor with the original indexed-array length
    emitter.instruction(&format!("b.ge {}", done_label));                       // finish compaction after moving every trailing element
    if pairs {
        emitter.instruction("lsl x14, x13, #4");                                // scale the source cursor by the 16-byte string slot size
        emitter.instruction("add x15, x10, x14");                               // compute the source string slot address
        emitter.instruction("sub x14, x14, #16");                               // convert the source byte offset into the destination byte offset
        emitter.instruction("add x14, x10, x14");                               // compute the destination string slot address
        emitter.instruction("ldp x16, x17, [x15]");                             // load the trailing string payload that slides toward the front
        emitter.instruction("stp x16, x17, [x14]");                             // store the trailing string payload into the previous slot
    } else {
        emitter.instruction("ldr x14, [x10, x13, lsl #3]");                     // load the trailing pointer-sized payload that slides toward the front
        emitter.instruction("sub x15, x13, #1");                                // compute the previous slot index after removing the first element
        emitter.instruction("str x14, [x10, x15, lsl #3]");                     // store the trailing payload into the previous slot
    }
    emitter.instruction("add x13, x13, #1");                                    // advance to the next trailing source slot
    emitter.instruction(&format!("b {}", loop_label));                          // continue compacting until the original length is exhausted
    emitter.label(done_label);
}

/// Slides x86_64 indexed-array payloads one slot left after removing the first element.
pub fn emit_array_shift_compact_x86_64(emitter: &mut impl Emitter, pairs: bool, loop_label: &str, done_label: &str) {
    packed_slots::emit_packed_payload_x86_64(emitter, "r11", "rax");
    emitter.instruction("mov rcx, 1");                                          // start the source cursor at the second live element
    emitter.label(loop_label);
    emitter.instruction("cmp rcx, r10");                                        // compare the source cursor with the original indexed-array length
    emitter.instruction(&format!("jge {}", done_label));                        // finish compaction after moving every trailing element
    if pairs {
        emitter.instruction("mov rdx, rcx");                                    // copy the string source cursor before scaling it
        emitter.instruction("shl rdx, 4");                                      // scale the source cursor by the 16-byte string slot size
        emitter.instruction("lea rdi, [r11 + rdx]");                            // compute the source string slot address
        emitter.instruction("sub rdx, 16");                                     // convert the source byte offset into the destination byte offset
        emitter.instruction("lea rsi, [r11 + rdx]");                            // compute the destination string slot address
        emitter.instruction("mov rdx, QWORD PTR [rdi]");                        // load the trailing string pointer that slides toward the front
        emitter.instruction("mov QWORD PTR [rsi], rdx");                        // store the trailing string pointer into the previous slot
        emitter.instruction("mov rdx, QWORD PTR [rdi + 8]");                    // load the trailing string length that slides toward the front
        emitter.instruction("mov QWORD PTR [rsi + 8], rdx");                    // store the trailing string length into the previous slot
    } else {
        emitter.instruction("mov rdx, QWORD PTR [r11 + rcx * 8]");              // load the trailing pointer-sized payload that slides toward the front
        emitter.instruction("mov QWORD PTR [r11 + rcx * 8 - 8], rdx");          // store the trailing payload into the previous slot
    }
    emitter.instruction("add rcx, 1");                                          // advance to the next trailing source slot
    emitter.instruction(&format!("jmp {}", loop_label));                        // continue compacting until the original length is exhausted
    emitter.label(done_label);
}
