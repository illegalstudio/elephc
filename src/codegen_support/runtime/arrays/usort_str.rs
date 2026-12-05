//! Purpose:
//! Emits the `__rt_usort_str` runtime helper used by `usort()` when the receiver is an indexed
//! string array. String arrays store 16-byte `[ptr:8][len:8]` payload slots, so the 8-byte slot
//! thunk of `__rt_usort` cannot read them; this stub selects the string thunk instead.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The algorithm is the shared stable `O(n log n)` merge sort (`__rt_merge_sort`), matching
//!   PHP 8's stable `usort()` ordering for elements the comparator reports equal.
//! - The comparator ABI mirrors a PHP function of two string parameters: on AArch64 `x0`/`x1`
//!   carry the left pointer/length, `x2`/`x3` the right pointer/length, and `x4` the optional
//!   capture environment; on x86_64 the same values land in `rdi`/`rsi`, `rdx`/`rcx`, and `r8`.
//!   The integer result is read from `x0`/`rax`.
//! - Slots are permuted in place at the end, so string payload ownership stays with the array
//!   and no refcount traffic is needed; a comparator that throws leaves the array untouched.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// usort_str: sorts an indexed string array in place through a user comparator.
///
/// Input: AArch64 `x0` = comparator address, `x1` = array pointer, `x2` = optional
/// capture environment pointer (0 when the comparator takes no environment);
/// x86_64 `rdi` / `rsi` / `rdx` respectively.
/// Output: none — the array payload is reordered in place and keys are implicitly
/// renumbered because indexed arrays carry no key storage.
/// Arrays shorter than two elements return immediately.
pub fn emit_usort_str(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: usort_str ---");
    emitter.label_global("__rt_usort_str");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x4, x0");                                  // user comparator address for the thunk
            emitter.instruction("mov x5, x2");                                  // optional capture environment for the thunk
            emitter.instruction("ldr x6, [x1]");                                // x6 = element count from the array header
            emitter.instruction("lsl x6, x6, #4");                              // x6 = payload size in bytes (16-byte slots)
            emitter.instruction("add x0, x1, #24");                             // x0 = first payload slot, past the array header
            emitter.instruction("mov x1, x6");                                  // x1 = payload size in bytes
            emitter.instruction("mov x2, #16");                                 // element size in bytes
            abi::emit_symbol_address(emitter, "x3", "__rt_msort_cmp_user_str");
            emitter.instruction("b __rt_merge_sort");                           // tail-call the shared stable merge sort
        }
        Arch::X86_64 => {
            emitter.instruction("mov r8, rdi");                                 // user comparator address for the thunk
            emitter.instruction("mov r9, rdx");                                 // optional capture environment for the thunk
            emitter.instruction("mov rdi, rsi");                                // rdi = array pointer
            emitter.instruction("mov rsi, QWORD PTR [rdi]");                    // rsi = element count from the array header
            emitter.instruction("shl rsi, 4");                                  // rsi = payload size in bytes (16-byte slots)
            emitter.instruction("add rdi, 24");                                 // rdi = first payload slot, past the array header
            emitter.instruction("mov edx, 16");                                 // element size in bytes
            abi::emit_symbol_address(emitter, "rcx", "__rt_msort_cmp_user_str");
            emitter.instruction("jmp __rt_merge_sort");                         // tail-jump into the shared stable merge sort
        }
    }

    // -- thunk: call the user comparator with the two string slots and the environment --
    emitter.blank();
    emitter.comment("--- runtime: usort_str ---");
    emitter.label_global("__rt_usort_str");

    // Frame (96 bytes): [0]=length [8]=base [16]=i [24]=keyptr [32]=keylen
    //                   [40]=j [48]=comparator [56]=env [80]=x29,x30
    emitter.instruction("sub sp, sp, #96");                                     // reserve the insertion-sort state that must survive comparator calls
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #48]");                                   // save the comparator address for every inner-loop call
    emitter.instruction("str x2, [sp, #56]");                                   // save the optional comparator capture environment pointer
    elephc_memoir::values::packed_slots::emit_load_length(emitter, "x9", "x1"); // x9 = array length from the header
    emitter.instruction("str x9, [sp, #0]");                                    // save the array length
    emitter.instruction("str x1, [sp, #8]");                                    // save the packed array base
    emitter.instruction("mov x9, #1");                                          // outer-loop index i = 1
    emitter.instruction("str x9, [sp, #16]");                                   // save i

    emitter.label("__rt_usort_str_outer");
    emitter.instruction("ldr x3, [sp, #16]");                                   // reload i
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload the array length
    emitter.instruction("cmp x3, x1");                                          // compare i with the array length
    emitter.instruction("b.ge __rt_usort_str_done");                            // i >= length: sorting complete
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the packed array owner
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "x9", "x2", "x3",
    );
    elephc_memoir::values::packed_slots::emit_load_slot_pair(emitter, "x4", "x5", "x9");
    emitter.instruction("str x4, [sp, #24]");                                   // save keyptr across comparator calls
    emitter.instruction("str x5, [sp, #32]");                                   // save keylen across comparator calls
    emitter.instruction("sub x6, x3, #1");                                      // j = i - 1 (scan the sorted prefix)
    emitter.instruction("str x6, [sp, #40]");                                   // save j

    emitter.label("__rt_usort_str_inner");
    emitter.instruction("ldr x6, [sp, #40]");                                   // reload j
    emitter.instruction("cmp x6, #0");                                          // is j below the start of the array?
    emitter.instruction("b.lt __rt_usort_str_insert");                          // insertion point reached
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the packed array owner
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "x9", "x2", "x6",
    );
    elephc_memoir::values::packed_slots::emit_load_slot_pair(emitter, "x0", "x1", "x9");
    emitter.instruction("ldr x2, [sp, #24]");                                   // comparator arg b: keyptr
    emitter.instruction("ldr x3, [sp, #32]");                                   // comparator arg b: keylen
    emitter.instruction("ldr x4, [sp, #56]");                                   // pass the capture environment after the compared string pair
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the comparator address
    emitter.instruction("blr x9");                                              // x0 = comparator(data[j], key)
    emitter.instruction("cmp x0, #0");                                          // is data[j] already ordered at or before the key?
    emitter.instruction("b.le __rt_usort_str_insert");                          // ordered: insert here, which keeps equal elements stable
    emitter.instruction("ldr x6, [sp, #40]");                                   // reload j for the shift
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the packed array owner
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "x9", "x2", "x6",
    );
    elephc_memoir::values::packed_slots::emit_load_slot_pair(emitter, "x10", "x11", "x9");
    emitter.instruction("add x13, x6, #1");                                     // select the slot to the right of j
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "x12", "x2", "x13",
    );
    elephc_memoir::values::packed_slots::emit_store_slot_pair(emitter, "x12", "x10", "x11");
    emitter.instruction("sub x6, x6, #1");                                      // j -= 1 (continue scanning left)
    emitter.instruction("str x6, [sp, #40]");                                   // save j
    emitter.instruction("b __rt_usort_str_inner");                              // continue the inner loop

    emitter.label("__rt_usort_str_insert");
    emitter.instruction("ldr x6, [sp, #40]");                                   // reload j
    emitter.instruction("add x12, x6, #1");                                     // insertion index j + 1
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the packed array owner
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload keyptr
    emitter.instruction("ldr x11, [sp, #32]");                                  // reload keylen
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "x13", "x2", "x12",
    );
    elephc_memoir::values::packed_slots::emit_store_slot_pair(emitter, "x13", "x10", "x11");
    emitter.instruction("ldr x3, [sp, #16]");                                   // reload i
    emitter.instruction("add x3, x3, #1");                                      // advance the outer-loop index
    emitter.instruction("str x3, [sp, #16]");                                   // save i
    emitter.instruction("b __rt_usort_str_outer");                              // continue the outer loop

    emitter.label("__rt_usort_str_done");
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the insertion-sort state frame
    emitter.instruction("ret");                                                 // return (void, string array sorted in place)
}

/// x86_64 Linux implementation of the `__rt_usort_str` runtime helper.
///
/// Inputs (System V): `rdi` = comparator address, `rsi` = array pointer,
/// `rdx` = optional capture environment pointer.
/// Uses the same stable insertion sort as the AArch64 path; the comparator is
/// invoked with `rdi`/`rsi` = left pointer/length, `rdx`/`rcx` = right
/// pointer/length, `r8` = environment, and returns the ordering in `rax`.
/// Emits `__rt_usort_str` as a global label.
fn emit_usort_str_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: usort_str ---");
    emitter.label_global("__rt_usort_str");

    // Frame (rbp-relative): [-8]=length [-16]=base [-24]=i [-32]=keyptr
    //                       [-40]=keylen [-48]=j [-56]=comparator [-64]=env
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 64");                                         // reserve the insertion-sort state slots and keep rsp 16-byte aligned
    emitter.instruction("mov QWORD PTR [rbp - 56], rdi");                       // save the comparator address for every inner-loop call
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // save the optional comparator capture environment pointer
    elephc_memoir::values::packed_slots::emit_load_length(emitter, "r8", "rsi"); // r8 = array length from the header
    emitter.instruction("mov QWORD PTR [rbp - 8], r8");                         // save the array length
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the packed array base
    emitter.instruction("mov r8, 1");                                           // outer-loop index i = 1
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // save i

    emitter.label("__rt_usort_str_outer_linux_x86_64");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload i
    emitter.instruction("cmp r10, QWORD PTR [rbp - 8]");                        // compare i with the array length
    emitter.instruction("jge __rt_usort_str_done_linux_x86_64");                // i >= length: sorting complete
    emitter.instruction("mov r9, QWORD PTR [rbp - 16]");                        // reload the packed array owner
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "rcx", "r9", "r10",
    );
    elephc_memoir::values::packed_slots::emit_load_slot_pair(emitter, "rax", "r8", "rcx");
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save keyptr across comparator calls
    emitter.instruction("mov QWORD PTR [rbp - 40], r8");                        // save keylen across comparator calls
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the unscaled outer-loop index
    emitter.instruction("sub r10, 1");                                          // j = i - 1 (scan the sorted prefix)
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save j

    emitter.label("__rt_usort_str_inner_linux_x86_64");
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload j
    emitter.instruction("cmp r9, 0");                                           // is j below the start of the array?
    emitter.instruction("jl __rt_usort_str_insert_linux_x86_64");               // insertion point reached
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the packed array owner
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "r11", "r10", "r9",
    );
    elephc_memoir::values::packed_slots::emit_load_slot_pair(emitter, "rdi", "rsi", "r11");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // comparator arg b: keyptr
    emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                       // comparator arg b: keylen
    emitter.instruction("mov r8, QWORD PTR [rbp - 64]");                        // pass the capture environment after the compared string pair
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the comparator address
    emitter.instruction("call r11");                                            // rax = comparator(data[j], key)
    emitter.instruction("cmp rax, 0");                                          // is data[j] already ordered at or before the key?
    emitter.instruction("jle __rt_usort_str_insert_linux_x86_64");              // ordered: insert here, which keeps equal elements stable
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload j for the shift
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the packed array owner
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "rcx", "r11", "r9",
    );
    elephc_memoir::values::packed_slots::emit_load_slot_pair(emitter, "r10", "rax", "rcx");
    emitter.instruction("lea r8, [r9 + 1]");                                    // select the slot to the right of j
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "rcx", "r11", "r8",
    );
    elephc_memoir::values::packed_slots::emit_store_slot_pair(emitter, "rcx", "r10", "rax");
    emitter.instruction("mov r10, QWORD PTR [rbp - 48]");                       // reload the unscaled inner-loop index
    emitter.instruction("sub r10, 1");                                          // j -= 1 (continue scanning left)
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save j
    emitter.instruction("jmp __rt_usort_str_inner_linux_x86_64");               // continue the inner loop

    emitter.label("__rt_usort_str_insert_linux_x86_64");
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload j
    emitter.instruction("add r9, 1");                                           // insertion index j + 1
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the packed array owner
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload keyptr
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload keylen
    elephc_memoir::values::packed_slots::emit_indexed_pair_address(
        emitter, "rcx", "r11", "r9",
    );
    elephc_memoir::values::packed_slots::emit_store_slot_pair(emitter, "rcx", "r10", "rax");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload i
    emitter.instruction("add r10, 1");                                          // advance the outer-loop index
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // save i
    emitter.instruction("jmp __rt_usort_str_outer_linux_x86_64");               // continue the outer loop

    emitter.label("__rt_usort_str_done_linux_x86_64");
    emitter.instruction("add rsp, 64");                                         // release the insertion-sort state slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return (void, string array sorted in place)
}
