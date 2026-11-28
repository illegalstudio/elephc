//! Purpose:
//! Emits the `__rt_usort_str` runtime helper assembly used by `usort()` when the
//! receiver is an indexed string array. String arrays store 16-byte
//! `[ptr:8][len:8]` payload slots, so the 8-byte slot permuter `__rt_usort` cannot
//! reorder them without corrupting the descriptors.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The algorithm is a stable binary insertion sort over whole 16-byte slots, matching
//!   PHP 8's stable `usort()` ordering for elements the comparator reports equal. Each element
//!   is located with a binary search over the sorted prefix, so a consistent comparator costs
//!   O(n log n) callback calls instead of the O(n^2) calls of a linear scan.
//! - The comparator ABI mirrors a PHP function of two string parameters: on
//!   AArch64 `x0`/`x1` carry the left pointer/length, `x2`/`x3` the right
//!   pointer/length, and `x4` the optional capture environment; on x86_64 the
//!   same values land in `rdi`/`rsi`, `rdx`/`rcx`, and `r8`. The integer result is
//!   read from `x0`/`rax`.
//! - Every piece of loop state lives in the frame because the comparator callback
//!   is free to clobber all caller-saved registers; the helper itself touches no
//!   callee-saved register other than the frame pointer.
//! - The binary search halves its range every iteration, so it terminates whatever the
//!   comparator answers, and the in-place shift moves whole slots without refcount traffic.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// usort_str: sorts an indexed string array in place through a user comparator.
///
/// Input: AArch64 `x0` = comparator address, `x1` = array pointer, `x2` = optional
/// capture environment pointer (0 when the comparator takes no environment);
/// x86_64 `rdi` / `rsi` / `rdx` respectively.
/// Output: none — the array payload is reordered in place and keys are implicitly
/// renumbered because indexed arrays carry no key storage.
/// Arrays shorter than two elements return immediately.
pub fn emit_usort_str(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_usort_str_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: usort_str ---");
    emitter.label_global("__rt_usort_str");

    // Frame (96 bytes): [0]=length [8]=base [16]=i [24]=keyptr [32]=keylen
    //                   [40]=mid [48]=comparator [56]=env [64]=lo [72]=hi
    //                   [80]=x29,x30
    emitter.instruction("sub sp, sp, #96");                                     // reserve the sort state that must survive comparator calls
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #48]");                                   // save the comparator address for every search call
    emitter.instruction("str x2, [sp, #56]");                                   // save the optional comparator capture environment pointer
    emitter.instruction("ldr x9, [x1]");                                        // x9 = array length from the header
    emitter.instruction("str x9, [sp, #0]");                                    // save the array length
    emitter.instruction("cmp x9, #2");                                          // check if the array has fewer than two elements
    emitter.instruction("b.lt __rt_usort_str_done");                            // if length < 2, already sorted
    emitter.instruction("add x9, x1, #24");                                     // x9 = base of the data region (skip the fixed header)
    emitter.instruction("str x9, [sp, #8]");                                    // save the data base
    emitter.instruction("mov x9, #1");                                          // outer-loop index i = 1
    emitter.instruction("str x9, [sp, #16]");                                   // save i

    // -- outer loop: insert each string into the sorted prefix --
    emitter.label("__rt_usort_str_outer");
    emitter.instruction("ldr x3, [sp, #16]");                                   // reload i
    emitter.instruction("ldr x4, [sp, #0]");                                    // reload the array length
    emitter.instruction("cmp x3, x4");                                          // is the whole array consumed?
    emitter.instruction("b.ge __rt_usort_str_done");                            // i >= length: sorting complete
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the data base
    emitter.instruction("add x9, x2, x3, lsl #4");                              // x9 = &data[i] (16-byte string slots)
    emitter.instruction("ldr x4, [x9]");                                        // keyptr = data[i] string pointer
    emitter.instruction("ldr x5, [x9, #8]");                                    // keylen = data[i] string length
    emitter.instruction("str x4, [sp, #24]");                                   // save keyptr across comparator calls
    emitter.instruction("str x5, [sp, #32]");                                   // save keylen across comparator calls
    emitter.instruction("str xzr, [sp, #64]");                                  // binary-search low bound lo = 0
    emitter.instruction("str x3, [sp, #72]");                                   // binary-search high bound hi = i

    // -- binary search: find the first position whose string is greater than the key --
    emitter.label("__rt_usort_str_search");
    emitter.instruction("ldr x6, [sp, #64]");                                   // reload lo
    emitter.instruction("ldr x7, [sp, #72]");                                   // reload hi
    emitter.instruction("cmp x6, x7");                                          // has the range collapsed to the insertion point?
    emitter.instruction("b.ge __rt_usort_str_insert");                          // lo >= hi: insert at lo
    emitter.instruction("add x9, x6, x7");                                      // sum the bounds
    emitter.instruction("lsr x9, x9, #1");                                      // mid = (lo + hi) / 2
    emitter.instruction("str x9, [sp, #40]");                                   // save mid across the comparator call
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the data base
    emitter.instruction("add x10, x2, x9, lsl #4");                             // x10 = &data[mid]
    emitter.instruction("ldr x0, [x10]");                                       // comparator arg a: data[mid] string pointer
    emitter.instruction("ldr x1, [x10, #8]");                                   // comparator arg a: data[mid] string length
    emitter.instruction("ldr x2, [sp, #24]");                                   // comparator arg b: keyptr
    emitter.instruction("ldr x3, [sp, #32]");                                   // comparator arg b: keylen
    emitter.instruction("ldr x4, [sp, #56]");                                   // pass the capture environment after the compared string pair
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the comparator address
    emitter.instruction("blr x11");                                             // x0 = comparator(data[mid], key)
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload mid after the comparator call
    emitter.instruction("cmp x0, #0");                                          // is data[mid] at or before the key?
    emitter.instruction("b.le __rt_usort_str_search_upper");                    // ordered: search the upper half, keeping equal elements stable
    emitter.instruction("str x9, [sp, #72]");                                   // key belongs before data[mid]: hi = mid
    emitter.instruction("b __rt_usort_str_search");                             // continue the binary search

    emitter.label("__rt_usort_str_search_upper");
    emitter.instruction("add x9, x9, #1");                                      // lo = mid + 1
    emitter.instruction("str x9, [sp, #64]");                                   // save the upper bound
    emitter.instruction("b __rt_usort_str_search");                             // continue the binary search

    // -- shift the sorted prefix right and place the key --
    emitter.label("__rt_usort_str_insert");
    emitter.instruction("ldr x6, [sp, #64]");                                   // reload the insertion index lo
    emitter.instruction("ldr x3, [sp, #16]");                                   // reload i
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the data base
    emitter.instruction("mov x7, x3");                                          // shift cursor j = i

    emitter.label("__rt_usort_str_shift");
    emitter.instruction("cmp x7, x6");                                          // has the shift reached the insertion index?
    emitter.instruction("b.le __rt_usort_str_place");                           // j <= lo: the hole is open
    emitter.instruction("sub x9, x7, #1");                                      // derive the slot below the shift cursor
    emitter.instruction("add x10, x2, x9, lsl #4");                             // x10 = &data[j - 1]
    emitter.instruction("add x11, x2, x7, lsl #4");                             // x11 = &data[j]
    emitter.instruction("ldr x12, [x10]");                                      // data[j - 1] string pointer
    emitter.instruction("ldr x13, [x10, #8]");                                  // data[j - 1] string length
    emitter.instruction("str x12, [x11]");                                      // data[j] pointer = data[j - 1] pointer
    emitter.instruction("str x13, [x11, #8]");                                  // data[j] length = data[j - 1] length
    emitter.instruction("mov x7, x9");                                          // j -= 1
    emitter.instruction("b __rt_usort_str_shift");                              // continue shifting right

    emitter.label("__rt_usort_str_place");
    emitter.instruction("add x10, x2, x6, lsl #4");                             // x10 = &data[lo]
    emitter.instruction("ldr x12, [sp, #24]");                                  // reload keyptr
    emitter.instruction("ldr x13, [sp, #32]");                                  // reload keylen
    emitter.instruction("str x12, [x10]");                                      // data[lo] pointer = keyptr
    emitter.instruction("str x13, [x10, #8]");                                  // data[lo] length = keylen
    emitter.instruction("ldr x3, [sp, #16]");                                   // reload i
    emitter.instruction("add x3, x3, #1");                                      // advance the outer-loop index
    emitter.instruction("str x3, [sp, #16]");                                   // save i
    emitter.instruction("b __rt_usort_str_outer");                              // continue the outer loop

    emitter.label("__rt_usort_str_done");
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the sort state frame
    emitter.instruction("ret");                                                 // return (void, string array sorted in place)
}

/// x86_64 Linux implementation of the `__rt_usort_str` runtime helper.
///
/// Inputs (System V): `rdi` = comparator address, `rsi` = array pointer,
/// `rdx` = optional capture environment pointer.
/// Uses the same stable binary insertion sort as the AArch64 path; the comparator is
/// invoked with `rdi`/`rsi` = left pointer/length, `rdx`/`rcx` = right
/// pointer/length, `r8` = environment, and returns the ordering in `rax`.
/// Emits `__rt_usort_str` as a global label.
fn emit_usort_str_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: usort_str ---");
    emitter.label_global("__rt_usort_str");

    // Frame (rbp-relative): [-8]=length [-16]=base [-24]=i [-32]=keyptr
    //                       [-40]=keylen [-48]=j [-56]=comparator [-64]=env
    //                       [-72]=lo [-80]=hi [-88]=mid
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 96");                                         // reserve the insertion-sort state slots and keep rsp 16-byte aligned
    emitter.instruction("mov QWORD PTR [rbp - 56], rdi");                       // save the comparator address for every search call
    emitter.instruction("mov QWORD PTR [rbp - 64], rdx");                       // save the optional comparator capture environment pointer
    emitter.instruction("mov r8, QWORD PTR [rsi]");                             // r8 = array length from the header
    emitter.instruction("mov QWORD PTR [rbp - 8], r8");                         // save the array length
    emitter.instruction("cmp r8, 2");                                           // check if the array has fewer than two elements
    emitter.instruction("jl __rt_usort_str_done_linux_x86_64");                 // arrays of length zero or one are already sorted
    emitter.instruction("lea r8, [rsi + 24]");                                  // r8 = base of the data region (skip header)
    emitter.instruction("mov QWORD PTR [rbp - 16], r8");                        // save the data base
    emitter.instruction("mov r8, 1");                                           // outer-loop index i = 1
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // save i

    emitter.label("__rt_usort_str_outer_linux_x86_64");
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload i
    emitter.instruction("cmp r10, QWORD PTR [rbp - 8]");                        // is the whole array consumed?
    emitter.instruction("jge __rt_usort_str_done_linux_x86_64");                // i >= length: sorting complete
    emitter.instruction("mov r9, r10");                                         // copy the outer-loop index for slot addressing
    emitter.instruction("shl r9, 4");                                           // i * 16 (16-byte string slots)
    emitter.instruction("add r9, QWORD PTR [rbp - 16]");                        // r9 = &data[i]
    emitter.instruction("mov rax, QWORD PTR [r9]");                             // keyptr = data[i] string pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save keyptr across comparator calls
    emitter.instruction("mov rax, QWORD PTR [r9 + 8]");                         // keylen = data[i] string length
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // save keylen across comparator calls
    emitter.instruction("mov QWORD PTR [rbp - 72], 0");                         // binary-search low bound lo = 0
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // binary-search high bound hi = i

    emitter.label("__rt_usort_str_search_linux_x86_64");
    emitter.instruction("mov r10, QWORD PTR [rbp - 72]");                       // reload lo
    emitter.instruction("mov r11, QWORD PTR [rbp - 80]");                       // reload hi
    emitter.instruction("cmp r10, r11");                                        // has the range collapsed to the insertion point?
    emitter.instruction("jge __rt_usort_str_insert_linux_x86_64");              // lo >= hi: insert at lo
    emitter.instruction("lea rax, [r10 + r11]");                                // sum the bounds
    emitter.instruction("shr rax, 1");                                          // mid = (lo + hi) / 2
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // save mid across the comparator call
    emitter.instruction("mov r9, rax");                                         // copy mid for slot addressing
    emitter.instruction("shl r9, 4");                                           // mid * 16 (16-byte string slots)
    emitter.instruction("add r9, QWORD PTR [rbp - 16]");                        // r9 = &data[mid]
    emitter.instruction("mov rdi, QWORD PTR [r9]");                             // comparator arg a: data[mid] string pointer
    emitter.instruction("mov rsi, QWORD PTR [r9 + 8]");                         // comparator arg a: data[mid] string length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // comparator arg b: keyptr
    emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                       // comparator arg b: keylen
    emitter.instruction("mov r8, QWORD PTR [rbp - 64]");                        // pass the capture environment after the compared string pair
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the comparator address
    emitter.instruction("call r11");                                            // rax = comparator(data[mid], key)
    emitter.instruction("mov r10, QWORD PTR [rbp - 88]");                       // reload mid after the comparator call
    emitter.instruction("cmp rax, 0");                                          // is data[mid] at or before the key?
    emitter.instruction("jle __rt_usort_str_search_upper_linux_x86_64");        // ordered: search the upper half, keeping equal elements stable
    emitter.instruction("mov QWORD PTR [rbp - 80], r10");                       // key belongs before data[mid]: hi = mid
    emitter.instruction("jmp __rt_usort_str_search_linux_x86_64");              // continue the binary search

    emitter.label("__rt_usort_str_search_upper_linux_x86_64");
    emitter.instruction("add r10, 1");                                          // lo = mid + 1
    emitter.instruction("mov QWORD PTR [rbp - 72], r10");                       // save the upper bound
    emitter.instruction("jmp __rt_usort_str_search_linux_x86_64");              // continue the binary search

    emitter.label("__rt_usort_str_insert_linux_x86_64");
    emitter.instruction("mov r10, QWORD PTR [rbp - 72]");                       // reload the insertion index lo
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload i
    emitter.instruction("mov QWORD PTR [rbp - 48], r11");                       // shift cursor j = i

    emitter.label("__rt_usort_str_shift_linux_x86_64");
    emitter.instruction("mov r11, QWORD PTR [rbp - 48]");                       // reload j
    emitter.instruction("cmp r11, r10");                                        // has the shift reached the insertion index?
    emitter.instruction("jle __rt_usort_str_place_linux_x86_64");               // j <= lo: the hole is open
    emitter.instruction("mov r9, r11");                                         // copy j for slot addressing
    emitter.instruction("shl r9, 4");                                           // j * 16 (16-byte string slots)
    emitter.instruction("add r9, QWORD PTR [rbp - 16]");                        // r9 = &data[j]
    emitter.instruction("mov rax, QWORD PTR [r9 - 16]");                        // data[j - 1] string pointer
    emitter.instruction("mov rdx, QWORD PTR [r9 - 8]");                         // data[j - 1] string length
    emitter.instruction("mov QWORD PTR [r9], rax");                             // data[j] pointer = data[j - 1] pointer
    emitter.instruction("mov QWORD PTR [r9 + 8], rdx");                         // data[j] length = data[j - 1] length
    emitter.instruction("sub r11, 1");                                          // j -= 1
    emitter.instruction("mov QWORD PTR [rbp - 48], r11");                       // save the shift cursor
    emitter.instruction("jmp __rt_usort_str_shift_linux_x86_64");               // continue shifting right

    emitter.label("__rt_usort_str_place_linux_x86_64");
    emitter.instruction("mov r9, r10");                                         // copy the insertion index for slot addressing
    emitter.instruction("shl r9, 4");                                           // lo * 16 (16-byte string slots)
    emitter.instruction("add r9, QWORD PTR [rbp - 16]");                        // r9 = &data[lo]
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload keyptr
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // reload keylen
    emitter.instruction("mov QWORD PTR [r9], rax");                             // data[lo] pointer = keyptr
    emitter.instruction("mov QWORD PTR [r9 + 8], rdx");                         // data[lo] length = keylen
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload i
    emitter.instruction("add r10, 1");                                          // advance the outer-loop index
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // save i
    emitter.instruction("jmp __rt_usort_str_outer_linux_x86_64");               // continue the outer loop

    emitter.label("__rt_usort_str_done_linux_x86_64");
    emitter.instruction("add rsp, 96");                                         // release the sort state slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return (void, string array sorted in place)
}
