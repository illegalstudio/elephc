//! Purpose:
//! Emits the `__rt_usort`, `__rt_usort_done` runtime helper assembly for usort.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Sort helpers mutate array payload order in place and must preserve PHP comparison behavior for supported value kinds.
//! - The algorithm is a stable binary insertion sort: each element is placed with a binary search
//!   over the already-sorted prefix, so a consistent comparator costs O(n log n) callback calls
//!   instead of the O(n^2) calls of a bubble pass. The shift itself stays in place, moves raw
//!   slots, and runs no callback, so refcounted payload ownership is never observed twice.
//! - The binary search halves its range every iteration, so it terminates whatever the comparator
//!   answers (PHP's `<=>` against `NAN`, or a user callback that ignores its arguments used to
//!   swap the same pair forever before #1353). Equal elements are inserted after their equals,
//!   which keeps PHP 8's stable `usort()` ordering.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// usort: sort an integer array in-place using a user-defined comparison callback.
/// Input: x0 = callback function address, x1 = array pointer, x2 = optional callback environment pointer
/// Output: none (sorts in place)
/// The callback receives (a, b) and returns negative/zero/positive for ordering.
/// Uses a stable binary insertion sort, so it terminates whatever the comparator answers.
pub fn emit_usort(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_usort_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: usort ---");
    emitter.label_global("__rt_usort");

    // Frame (112 bytes): [0]=env [8]=base [16]=length [24]=i [32]=key
    //                    [40]=lo [48]=hi [56]=mid [64]=callback [80]=x29,x30 [96]=x19,x20
    emitter.instruction("sub sp, sp, #112");                                    // reserve the sort state that must survive comparator calls
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("stp x19, x20, [sp, #96]");                             // preserve the callee-saved registers this helper uses
    emitter.instruction("str x0, [sp, #64]");                                   // save the comparator address for every search call
    emitter.instruction("str x2, [sp, #0]");                                    // save the optional comparator capture environment pointer
    emitter.instruction("ldr x9, [x1]");                                        // x9 = array length from the header
    emitter.instruction("str x9, [sp, #16]");                                   // save the array length
    emitter.instruction("cmp x9, #2");                                          // check if the array has fewer than two elements
    emitter.instruction("b.lt __rt_usort_done");                                // if length < 2, already sorted
    emitter.instruction("add x9, x1, #24");                                     // x9 = base of the data region (skip the fixed header)
    emitter.instruction("str x9, [sp, #8]");                                    // save the data base
    emitter.instruction("mov x9, #1");                                          // outer-loop index i = 1
    emitter.instruction("str x9, [sp, #24]");                                   // save i

    // -- outer loop: insert each element into the sorted prefix --
    emitter.label("__rt_usort_outer");
    emitter.instruction("ldr x3, [sp, #24]");                                   // reload i
    emitter.instruction("ldr x4, [sp, #16]");                                   // reload the array length
    emitter.instruction("cmp x3, x4");                                          // is the whole array consumed?
    emitter.instruction("b.ge __rt_usort_done");                                // i >= length: sorting complete
    emitter.instruction("ldr x5, [sp, #8]");                                    // reload the data base
    emitter.instruction("ldr x6, [x5, x3, lsl #3]");                            // key = data[i]
    emitter.instruction("str x6, [sp, #32]");                                   // save the key across comparator calls
    emitter.instruction("str xzr, [sp, #40]");                                  // binary-search low bound lo = 0
    emitter.instruction("str x3, [sp, #48]");                                   // binary-search high bound hi = i

    // -- binary search: find the first position whose element is greater than the key --
    emitter.label("__rt_usort_search");
    emitter.instruction("ldr x7, [sp, #40]");                                   // reload lo
    emitter.instruction("ldr x8, [sp, #48]");                                   // reload hi
    emitter.instruction("cmp x7, x8");                                          // has the range collapsed to the insertion point?
    emitter.instruction("b.ge __rt_usort_insert");                              // lo >= hi: insert at lo
    emitter.instruction("add x9, x7, x8");                                      // sum the bounds
    emitter.instruction("lsr x9, x9, #1");                                      // mid = (lo + hi) / 2
    emitter.instruction("str x9, [sp, #56]");                                   // save mid across the comparator call
    emitter.instruction("ldr x5, [sp, #8]");                                    // reload the data base
    emitter.instruction("ldr x0, [x5, x9, lsl #3]");                            // comparator arg a: data[mid]
    emitter.instruction("ldr x1, [sp, #32]");                                   // comparator arg b: key
    emitter.instruction("ldr x2, [sp, #0]");                                    // pass the capture environment after the compared pair
    emitter.instruction("ldr x10, [sp, #64]");                                  // reload the comparator address
    emitter.instruction("blr x10");                                             // x0 = comparator(data[mid], key)
    emitter.instruction("ldr x9, [sp, #56]");                                   // reload mid after the comparator call
    emitter.instruction("cmp x0, #0");                                          // is data[mid] at or before the key?
    emitter.instruction("b.le __rt_usort_search_upper");                        // ordered: search the upper half, keeping equal elements stable
    emitter.instruction("str x9, [sp, #48]");                                   // key belongs before data[mid]: hi = mid
    emitter.instruction("b __rt_usort_search");                                 // continue the binary search

    emitter.label("__rt_usort_search_upper");
    emitter.instruction("add x9, x9, #1");                                      // lo = mid + 1
    emitter.instruction("str x9, [sp, #40]");                                   // save the upper bound
    emitter.instruction("b __rt_usort_search");                                 // continue the binary search

    // -- shift the sorted prefix right and place the key --
    emitter.label("__rt_usort_insert");
    emitter.instruction("ldr x7, [sp, #40]");                                   // reload the insertion index lo
    emitter.instruction("ldr x3, [sp, #24]");                                   // reload i
    emitter.instruction("ldr x5, [sp, #8]");                                    // reload the data base
    emitter.instruction("mov x8, x3");                                          // shift cursor j = i
    emitter.label("__rt_usort_shift");
    emitter.instruction("cmp x8, x7");                                          // has the shift reached the insertion index?
    emitter.instruction("b.le __rt_usort_place");                               // j <= lo: the hole is open
    emitter.instruction("sub x10, x8, #1");                                     // derive the slot below the shift cursor
    emitter.instruction("ldr x9, [x5, x10, lsl #3]");                           // x9 = data[j - 1]
    emitter.instruction("str x9, [x5, x8, lsl #3]");                            // data[j] = data[j - 1]
    emitter.instruction("sub x8, x8, #1");                                      // j -= 1
    emitter.instruction("b __rt_usort_shift");                                  // continue shifting right

    emitter.label("__rt_usort_place");
    emitter.instruction("ldr x6, [sp, #32]");                                   // reload the key
    emitter.instruction("str x6, [x5, x7, lsl #3]");                            // data[lo] = key
    emitter.instruction("ldr x3, [sp, #24]");                                   // reload i
    emitter.instruction("add x3, x3, #1");                                      // advance the outer-loop index
    emitter.instruction("str x3, [sp, #24]");                                   // save i
    emitter.instruction("b __rt_usort_outer");                                  // continue the outer loop

    // -- done --
    emitter.label("__rt_usort_done");

    // -- tear down stack frame and return --
    emitter.instruction("ldp x19, x20, [sp, #96]");                             // restore callee-saved x19, x20
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #112");                                    // deallocate the sort state frame
    emitter.instruction("ret");                                                 // return (void, array sorted in place)
}

/// x86_64 Linux implementation of the usort runtime helper.
///
/// Inputs (cdecl): rdi = callback, rsi = array ptr, rdx = optional capture env
/// Uses a stable binary insertion sort; arrays with < 2 elements are already sorted.
/// Emits `__rt_usort` as a global label.
fn emit_usort_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: usort ---");
    emitter.label_global("__rt_usort");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving local usort() state
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the callback pointer, array pointer, and bounds
    emitter.instruction("push rbx");                                            // preserve the shift cursor across comparator callback invocations
    emitter.instruction("push r12");                                            // preserve the comparator callback pointer across nested comparator calls
    emitter.instruction("push r13");                                            // preserve the indexed-array payload base across nested comparator calls
    emitter.instruction("push r14");                                            // preserve the indexed-array length across nested comparator calls
    emitter.instruction("push r15");                                            // preserve the outer-loop index across nested comparator calls
    // Five pushes after `push rbp` leave rsp 8 bytes off a 16-byte boundary: 40 bytes of locals
    // realign it, so `call r12` enters the comparator (compiled PHP that can reach libc, as a
    // precision deprecation's error handler does) on the System V boundary.
    emitter.instruction("sub rsp, 40");                                         // reserve the environment pointer, key, bounds, and mid slots and realign rsp to 16 bytes
    emitter.instruction("mov r12, rdi");                                        // preserve the comparator callback address for every search call
    emitter.instruction("mov QWORD PTR [rbp - 48], rdx");                       // save optional callback environment pointer for captured comparator wrappers
    emitter.instruction("mov r14, QWORD PTR [rsi]");                            // load the indexed-array logical length once
    emitter.instruction("cmp r14, 2");                                          // does the indexed array contain fewer than two elements?
    emitter.instruction("jl __rt_usort_done_linux_x86_64");                     // arrays of length zero or one are already sorted
    emitter.instruction("lea r13, [rsi + 24]");                                 // point at the indexed-array payload region just after the fixed 24-byte header
    emitter.instruction("mov r15, 1");                                          // outer-loop index i = 1

    emitter.label("__rt_usort_outer_linux_x86_64");
    emitter.instruction("cmp r15, r14");                                        // is the whole array consumed?
    emitter.instruction("jge __rt_usort_done_linux_x86_64");                    // i >= length: sorting complete
    emitter.instruction("mov rax, QWORD PTR [r13 + r15 * 8]");                  // load the key from the current indexed-array slot
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the key across comparator calls
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // binary-search low bound lo = 0
    emitter.instruction("mov QWORD PTR [rbp - 72], r15");                       // binary-search high bound hi = i

    emitter.label("__rt_usort_search_linux_x86_64");
    emitter.instruction("mov rbx, QWORD PTR [rbp - 64]");                       // reload lo
    emitter.instruction("mov r10, QWORD PTR [rbp - 72]");                       // reload hi
    emitter.instruction("cmp rbx, r10");                                        // has the range collapsed to the insertion point?
    emitter.instruction("jge __rt_usort_insert_linux_x86_64");                  // lo >= hi: insert at lo
    emitter.instruction("lea r11, [rbx + r10]");                                // sum the bounds
    emitter.instruction("shr r11, 1");                                          // mid = (lo + hi) / 2
    emitter.instruction("mov QWORD PTR [rbp - 80], r11");                       // save mid across the comparator call
    emitter.instruction("mov rdi, QWORD PTR [r13 + r11 * 8]");                  // comparator arg a: data[mid]
    emitter.instruction("mov rsi, QWORD PTR [rbp - 56]");                       // comparator arg b: key
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // pass the capture environment after the compared pair
    emitter.instruction("call r12");                                            // invoke the user comparator on the probed pair
    emitter.instruction("mov r11, QWORD PTR [rbp - 80]");                       // reload mid after the comparator call
    emitter.instruction("test rax, rax");                                       // is data[mid] at or before the key?
    emitter.instruction("jle __rt_usort_search_upper_linux_x86_64");            // ordered: search the upper half, keeping equal elements stable
    emitter.instruction("mov QWORD PTR [rbp - 72], r11");                       // key belongs before data[mid]: hi = mid
    emitter.instruction("jmp __rt_usort_search_linux_x86_64");                  // continue the binary search

    emitter.label("__rt_usort_search_upper_linux_x86_64");
    emitter.instruction("add r11, 1");                                          // lo = mid + 1
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // save the upper bound
    emitter.instruction("jmp __rt_usort_search_linux_x86_64");                  // continue the binary search

    emitter.label("__rt_usort_insert_linux_x86_64");
    emitter.instruction("mov rbx, QWORD PTR [rbp - 64]");                       // reload the insertion index lo
    emitter.instruction("mov r10, r15");                                        // shift cursor j = i

    emitter.label("__rt_usort_shift_linux_x86_64");
    emitter.instruction("cmp r10, rbx");                                        // has the shift reached the insertion index?
    emitter.instruction("jle __rt_usort_place_linux_x86_64");                   // j <= lo: the hole is open
    emitter.instruction("mov rax, QWORD PTR [r13 + r10 * 8 - 8]");              // x9 = data[j - 1]
    emitter.instruction("mov QWORD PTR [r13 + r10 * 8], rax");                  // data[j] = data[j - 1]
    emitter.instruction("sub r10, 1");                                          // j -= 1
    emitter.instruction("jmp __rt_usort_shift_linux_x86_64");                   // continue shifting right

    emitter.label("__rt_usort_place_linux_x86_64");
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the key
    emitter.instruction("mov QWORD PTR [r13 + rbx * 8], rax");                  // data[lo] = key
    emitter.instruction("add r15, 1");                                          // advance the outer-loop index
    emitter.instruction("jmp __rt_usort_outer_linux_x86_64");                   // continue the outer loop

    emitter.label("__rt_usort_done_linux_x86_64");
    emitter.instruction("add rsp, 40");                                         // release the comparator search slots before restoring callee-saved registers
    emitter.instruction("pop r15");                                             // restore the saved outer-loop index after the x86_64 usort() helper finishes
    emitter.instruction("pop r14");                                             // restore the saved indexed-array length after the x86_64 usort() helper finishes
    emitter.instruction("pop r13");                                             // restore the saved indexed-array payload base after the x86_64 usort() helper finishes
    emitter.instruction("pop r12");                                             // restore the saved comparator callback register after the x86_64 usort() helper finishes
    emitter.instruction("pop rbx");                                             // restore the saved shift cursor after the x86_64 usort() helper finishes
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning from the x86_64 usort() helper
    emitter.instruction("ret");                                                 // return after sorting the indexed array in place through the comparator callback
}
