//! Purpose:
//! Emits scalar and boxed `array_multisort` runtime helpers over two parallel indexed arrays.
//! Orders rows by the first array and uses the second array to break equal-key ties.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The scalar helper compares signed integer slots directly.
//! - The boxed helper calls the shared PHP Mixed comparator after codegen validates scalar tags.
//! - Both helpers reject unequal lengths before moving any slot owner.
//! - `emit_array_multisort_n` adds the generalized variadic helper `__rt_array_multisort_n`:
//!   a descriptor-driven lockstep bubble sort over N receivers with per-array comparator
//!   function pointers, plus the comparator thunks codegen selects for each receiver's storage
//!   kind, sort flag and order.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// array_multisort: sort arr1 ascending in place, reordering arr2 in tandem.
/// Input:  x0 = arr1 pointer (primary sort key), x1 = arr2 pointer (reordered to match)
/// Output: x0 = one on success, zero for unequal lengths
///
/// Lexicographic tandem bubble sort: adjacent rows are compared by arr1 and then arr2, and both
/// rows move together. Returns one for success and zero when the array lengths differ.
pub fn emit_array_multisort(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_multisort_linux_x86_64(emitter);
        emit_array_multisort_boxed_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_multisort ---");
    emitter.label_global("__rt_array_multisort");
    emitter.instruction("ldr x9, [x0]");                                        // x9 = arr1 length (used for both arrays)
    emitter.instruction("ldr x8, [x1]");                                        // x8 = arr2 length for the consistency check
    emitter.instruction("cmp x9, x8");                                          // PHP requires every sorted array to have equal length
    emitter.instruction("b.ne __rt_array_multisort_mismatch");                  // reject before moving either array
    emitter.instruction("add x10, x0, #24");                                    // x10 = arr1 data base (skip header)
    emitter.instruction("add x11, x1, #24");                                    // x11 = arr2 data base (skip header)
    emitter.instruction("cmp x9, #2");                                          // arrays shorter than 2 elements are already sorted
    emitter.instruction("b.lt __rt_array_multisort_done");                      // nothing to sort
    emitter.label("__rt_array_multisort_outer");
    emitter.instruction("mov x12, #0");                                         // swapped flag = 0 for this pass
    emitter.instruction("mov x13, #0");                                         // inner index j = 0
    emitter.instruction("sub x14, x9, #1");                                     // x14 = length - 1 (last comparable index)
    emitter.label("__rt_array_multisort_inner");
    emitter.instruction("cmp x13, x14");                                        // has j reached length - 1?
    emitter.instruction("b.ge __rt_array_multisort_pass_end");                  // end of this bubble pass
    emitter.instruction("add x16, x13, #1");                                    // x16 = j + 1
    emitter.instruction("ldr x15, [x10, x13, lsl #3]");                         // x15 = arr1[j]
    emitter.instruction("ldr x17, [x10, x16, lsl #3]");                         // x17 = arr1[j+1]
    emitter.instruction("cmp x15, x17");                                        // compare the primary keys for these adjacent rows
    emitter.instruction("b.gt __rt_array_multisort_swap");                      // a descending primary pair must move together
    emitter.instruction("b.lt __rt_array_multisort_no_swap");                   // an ascending primary pair is already ordered
    emitter.instruction("ldr x5, [x11, x13, lsl #3]");                          // equal primary keys are ordered by arr2[j]
    emitter.instruction("ldr x6, [x11, x16, lsl #3]");                          // load arr2[j+1] as the secondary key
    emitter.instruction("cmp x5, x6");                                          // compare the secondary keys for an equal-primary pair
    emitter.instruction("b.le __rt_array_multisort_no_swap");                   // keep rows whose full key tuple is ordered or equal
    emitter.label("__rt_array_multisort_swap");
    emitter.instruction("str x17, [x10, x13, lsl #3]");                         // swap: arr1[j] = old arr1[j+1]
    emitter.instruction("str x15, [x10, x16, lsl #3]");                         // swap: arr1[j+1] = old arr1[j]
    emitter.instruction("cmp x10, x11");                                        // identical receivers already moved their shared row once
    emitter.instruction("b.eq __rt_array_multisort_swapped");                   // do not undo the primary swap through the same payload
    emitter.instruction("ldr x15, [x11, x13, lsl #3]");                         // x15 = arr2[j]
    emitter.instruction("ldr x17, [x11, x16, lsl #3]");                         // x17 = arr2[j+1]
    emitter.instruction("str x17, [x11, x13, lsl #3]");                         // tandem swap: arr2[j] = old arr2[j+1]
    emitter.instruction("str x15, [x11, x16, lsl #3]");                         // tandem swap: arr2[j+1] = old arr2[j]
    emitter.label("__rt_array_multisort_swapped");
    emitter.instruction("mov x12, #1");                                         // mark that a swap happened this pass
    emitter.label("__rt_array_multisort_no_swap");
    emitter.instruction("add x13, x13, #1");                                    // advance the inner index
    emitter.instruction("b __rt_array_multisort_inner");                        // continue the bubble pass
    emitter.label("__rt_array_multisort_pass_end");
    emitter.instruction("cbnz x12, __rt_array_multisort_outer");                // repeat passes until no swaps occur
    emitter.label("__rt_array_multisort_done");
    emitter.instruction("mov x0, #1");                                          // report successful sorting, including empty arrays
    emitter.instruction("ret");                                                 // return with both arrays sorted in place
    emitter.label("__rt_array_multisort_mismatch");
    emitter.instruction("mov x0, #0");                                          // report inconsistent array sizes without moving slots
    emitter.instruction("ret");                                                 // let codegen raise the catchable ValueError
    emit_array_multisort_boxed_aarch64(emitter);
}

/// x86_64 Linux implementation of `__rt_array_multisort`.
/// Input:  rdi = arr1 pointer, rsi = arr2 pointer
/// Output: rax = one on success, zero for unequal lengths
fn emit_array_multisort_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_multisort ---");
    emitter.label_global("__rt_array_multisort");
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // r9 = arr1 length (used for both arrays)
    emitter.instruction("cmp r9, QWORD PTR [rsi]");                             // PHP requires every sorted array to have equal length
    emitter.instruction("jne __rt_array_multisort_mismatch");                   // reject before moving either array
    emitter.instruction("lea r10, [rdi + 24]");                                 // r10 = arr1 data base (skip header)
    emitter.instruction("lea r11, [rsi + 24]");                                 // r11 = arr2 data base (skip header)
    emitter.instruction("cmp r9, 2");                                           // arrays shorter than 2 elements are already sorted
    emitter.instruction("jl __rt_array_multisort_done");                        // nothing to sort
    emitter.label("__rt_array_multisort_outer");
    emitter.instruction("xor r8, r8");                                          // swapped flag = 0 for this pass
    emitter.instruction("xor rax, rax");                                        // inner index j = 0
    emitter.label("__rt_array_multisort_inner");
    emitter.instruction("mov rcx, r9");                                         // copy the length
    emitter.instruction("sub rcx, 1");                                          // rcx = length - 1 (last comparable index)
    emitter.instruction("cmp rax, rcx");                                        // has j reached length - 1?
    emitter.instruction("jge __rt_array_multisort_pass_end");                   // end of this bubble pass
    emitter.instruction("mov rcx, QWORD PTR [r10 + rax * 8]");                  // rcx = arr1[j]
    emitter.instruction("mov rdx, QWORD PTR [r10 + rax * 8 + 8]");              // rdx = arr1[j+1]
    emitter.instruction("cmp rcx, rdx");                                        // compare the primary keys for these adjacent rows
    emitter.instruction("jg __rt_array_multisort_swap");                        // a descending primary pair must move together
    emitter.instruction("jl __rt_array_multisort_no_swap");                     // an ascending primary pair is already ordered
    emitter.instruction("mov rdi, QWORD PTR [r11 + rax * 8]");                  // equal primary keys are ordered by arr2[j]
    emitter.instruction("mov rsi, QWORD PTR [r11 + rax * 8 + 8]");              // load arr2[j+1] as the secondary key
    emitter.instruction("cmp rdi, rsi");                                        // compare the secondary keys for an equal-primary pair
    emitter.instruction("jle __rt_array_multisort_no_swap");                    // keep rows whose full key tuple is ordered or equal
    emitter.label("__rt_array_multisort_swap");
    emitter.instruction("mov QWORD PTR [r10 + rax * 8], rdx");                  // swap: arr1[j] = old arr1[j+1]
    emitter.instruction("mov QWORD PTR [r10 + rax * 8 + 8], rcx");              // swap: arr1[j+1] = old arr1[j]
    emitter.instruction("cmp r10, r11");                                        // identical receivers already moved their shared row once
    emitter.instruction("je __rt_array_multisort_swapped");                     // do not undo the primary swap through the same payload
    emitter.instruction("mov rcx, QWORD PTR [r11 + rax * 8]");                  // rcx = arr2[j]
    emitter.instruction("mov rdx, QWORD PTR [r11 + rax * 8 + 8]");              // rdx = arr2[j+1]
    emitter.instruction("mov QWORD PTR [r11 + rax * 8], rdx");                  // tandem swap: arr2[j] = old arr2[j+1]
    emitter.instruction("mov QWORD PTR [r11 + rax * 8 + 8], rcx");              // tandem swap: arr2[j+1] = old arr2[j]
    emitter.label("__rt_array_multisort_swapped");
    emitter.instruction("mov r8, 1");                                           // mark that a swap happened this pass
    emitter.label("__rt_array_multisort_no_swap");
    emitter.instruction("add rax, 1");                                          // advance the inner index
    emitter.instruction("jmp __rt_array_multisort_inner");                      // continue the bubble pass
    emitter.label("__rt_array_multisort_pass_end");
    emitter.instruction("test r8, r8");                                         // did any swap happen this pass?
    emitter.instruction("jnz __rt_array_multisort_outer");                      // repeat passes until no swaps occur
    emitter.label("__rt_array_multisort_done");
    emitter.instruction("mov eax, 1");                                          // report successful sorting, including empty arrays
    emitter.instruction("ret");                                                 // return with both arrays sorted in place
    emitter.label("__rt_array_multisort_mismatch");
    emitter.instruction("xor eax, eax");                                        // report inconsistent array sizes without moving slots
    emitter.instruction("ret");                                                 // let codegen raise the catchable ValueError
}

/// Emits the AArch64 tandem sorter for two indexed arrays of boxed Mixed cells.
///
/// Inputs are array payload pointers in x0 and x1. Codegen has already normalized both arrays
/// to pointer-sized Mixed slots and rejected non-scalar tags. The helper borrows every cell,
/// swaps slot owners without changing their counts, and returns one or zero like the scalar helper.
fn emit_array_multisort_boxed_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_multisort_boxed ---");
    emitter.label_global("__rt_array_multisort_boxed");
    emitter.instruction("sub sp, sp, #80");                                     // reserve sorter state and the saved frame record
    emitter.instruction("stp x29, x30, [sp, #64]");                             // preserve the caller across Mixed comparisons
    emitter.instruction("add x29, sp, #64");                                    // establish an aligned helper frame
    emitter.instruction("stp x0, x1, [sp]");                                    // retain both borrowed array payload pointers
    emitter.instruction("ldr x9, [x0]");                                        // load the primary array length
    emitter.instruction("ldr x10, [x1]");                                       // load the secondary array length
    emitter.instruction("cmp x9, x10");                                         // every row must have a value in both arrays
    emitter.instruction("b.ne __rt_array_multisort_boxed_mismatch");            // reject unequal lengths before moving cell owners
    emitter.instruction("str x9, [sp, #16]");                                   // preserve the common length across comparator calls
    emitter.instruction("cmp x9, #2");                                          // zero and one-row inputs are already ordered
    emitter.instruction("b.lt __rt_array_multisort_boxed_done");                // return success without reading any slot
    emitter.instruction("sub x9, x9, #1");                                      // at most length - 1 passes order any consistent comparison
    emitter.instruction("str x9, [sp, #56]");                                   // keep the remaining pass budget across comparator calls

    emitter.label("__rt_array_multisort_boxed_outer");
    emitter.instruction("str xzr, [sp, #24]");                                  // clear the swapped flag for this bubble pass
    emitter.instruction("str xzr, [sp, #32]");                                  // begin with the first adjacent row pair
    emitter.label("__rt_array_multisort_boxed_inner");
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the current left row index
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the common row count
    emitter.instruction("sub x10, x10, #1");                                    // the final row has no right-hand neighbor
    emitter.instruction("cmp x9, x10");                                         // has this pass compared every adjacent pair?
    emitter.instruction("b.hs __rt_array_multisort_boxed_pass_end");            // inspect whether another pass is required
    emitter.instruction("add x10, x9, #1");                                     // form the right row index
    emitter.instruction("ldr x11, [sp]");                                       // reload the primary array payload
    emitter.instruction("add x11, x11, #24");                                   // advance to its Mixed slot base
    emitter.instruction("ldr x0, [x11, x9, lsl #3]");                           // borrow the left primary Mixed cell
    emitter.instruction("ldr x1, [x11, x10, lsl #3]");                          // borrow the right primary Mixed cell
    emitter.instruction("stp x0, x1, [sp, #40]");                               // retain both primary cells across comparisons
    emitter.instruction("bl __rt_php_compare_slots");                           // apply PHP ordering to the primary keys
    emitter.instruction("cmp x0, #0");                                          // classify the primary comparison result
    emitter.instruction("b.gt __rt_array_multisort_boxed_swap");                // descending primary keys require a tandem move
    emitter.instruction("b.lt __rt_array_multisort_boxed_no_swap");             // ascending primary keys already determine the row order
    emitter.instruction("ldr x9, [sp, #32]");                                   // recover the left row index for the secondary lookup
    emitter.instruction("add x10, x9, #1");                                     // recover the adjacent right row index
    emitter.instruction("ldr x11, [sp, #8]");                                   // equal primary keys defer to the secondary array
    emitter.instruction("add x11, x11, #24");                                   // advance to the secondary Mixed slot base
    emitter.instruction("ldr x0, [x11, x9, lsl #3]");                           // borrow the left secondary Mixed cell
    emitter.instruction("ldr x1, [x11, x10, lsl #3]");                          // borrow the right secondary Mixed cell
    emitter.instruction("bl __rt_php_compare_slots");                           // apply PHP ordering to the secondary keys
    emitter.instruction("cmp x0, #0");                                          // equal full tuples stay stable
    emitter.instruction("b.le __rt_array_multisort_boxed_no_swap");             // ordered or equal secondary keys do not move

    // -- exchange both complete rows without changing Mixed cell ownership --
    emitter.label("__rt_array_multisort_boxed_swap");
    emitter.instruction("ldr x9, [sp, #32]");                                   // recover the left row index after comparator calls
    emitter.instruction("add x10, x9, #1");                                     // recover the adjacent right row index
    emitter.instruction("ldr x11, [sp]");                                       // reload the primary array payload
    emitter.instruction("add x11, x11, #24");                                   // advance to its Mixed slot base
    emitter.instruction("ldp x12, x13, [sp, #40]");                             // reload the borrowed primary cell pointers
    emitter.instruction("str x13, [x11, x9, lsl #3]");                          // transfer the right primary owner into the left slot
    emitter.instruction("str x12, [x11, x10, lsl #3]");                         // transfer the left primary owner into the right slot
    emitter.instruction("ldp x12, x13, [sp]");                                  // reload both payloads before considering the secondary swap
    emitter.instruction("cmp x12, x13");                                        // the same reference must exchange each pair only once
    emitter.instruction("b.eq __rt_array_multisort_boxed_swapped");             // skip the second exchange when the payloads coincide
    emitter.instruction("ldr x11, [sp, #8]");                                   // reload the secondary array payload
    emitter.instruction("add x11, x11, #24");                                   // advance to its Mixed slot base
    emitter.instruction("ldr x12, [x11, x9, lsl #3]");                          // load the left secondary cell owner
    emitter.instruction("ldr x13, [x11, x10, lsl #3]");                         // load the right secondary cell owner
    emitter.instruction("str x13, [x11, x9, lsl #3]");                          // transfer the right secondary owner into the left slot
    emitter.instruction("str x12, [x11, x10, lsl #3]");                         // transfer the left secondary owner into the right slot
    emitter.label("__rt_array_multisort_boxed_swapped");
    emitter.instruction("mov x11, #1");                                         // mark that this pass changed row order
    emitter.instruction("str x11, [sp, #24]");                                  // preserve the flag across later comparisons

    emitter.label("__rt_array_multisort_boxed_no_swap");
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the completed left row index
    emitter.instruction("add x9, x9, #1");                                      // advance to the next adjacent pair
    emitter.instruction("str x9, [sp, #32]");                                   // preserve the next index across comparator calls
    emitter.instruction("b __rt_array_multisort_boxed_inner");                  // continue the current bubble pass
    emitter.label("__rt_array_multisort_boxed_pass_end");
    emitter.instruction("ldr x9, [sp, #24]");                                   // inspect whether this pass moved any row
    emitter.instruction("cbz x9, __rt_array_multisort_boxed_done");             // no row moved in this pass: every tuple is ordered
    emitter.instruction("ldr x9, [sp, #56]");                                   // reload the remaining pass budget
    emitter.instruction("subs x9, x9, #1");                                     // spend one pass
    emitter.instruction("str x9, [sp, #56]");                                   // keep the remaining pass budget
    emitter.instruction("b.gt __rt_array_multisort_boxed_outer");               // repeat while the budget lasts; a NAN key stops here (#1353)
    emitter.label("__rt_array_multisort_boxed_done");
    emitter.instruction("mov x0, #1");                                          // report successful sorting, including empty arrays
    emitter.instruction("b __rt_array_multisort_boxed_return");                 // share the balanced frame epilogue
    emitter.label("__rt_array_multisort_boxed_mismatch");
    emitter.instruction("mov x0, #0");                                          // report unequal lengths without moving any cell owner
    emitter.label("__rt_array_multisort_boxed_return");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore the caller's frame and continuation
    emitter.instruction("add sp, sp, #80");                                     // release all sorter state
    emitter.instruction("ret");                                                 // return the status to codegen
}

/// Emits the System V x86_64 tandem sorter for two indexed arrays of boxed Mixed cells.
fn emit_array_multisort_boxed_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_multisort_boxed ---");
    emitter.label_global("__rt_array_multisort_boxed");
    emitter.instruction("push rbp");                                            // preserve the caller's frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame across Mixed comparisons
    emitter.instruction("sub rsp, 64");                                         // reserve sorter state with SysV call alignment
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // retain the borrowed primary array payload
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // retain the borrowed secondary array payload
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the primary array length
    emitter.instruction("cmp r10, QWORD PTR [rsi]");                            // every row must have a value in both arrays
    emitter.instruction("jne __rt_array_multisort_boxed_mismatch");             // reject unequal lengths before moving cell owners
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // preserve the common length across comparator calls
    emitter.instruction("cmp r10, 2");                                          // zero and one-row inputs are already ordered
    emitter.instruction("jl __rt_array_multisort_boxed_done");                  // return success without reading any slot
    emitter.instruction("lea r11, [r10 - 1]");                                  // at most length - 1 passes order any consistent comparison
    emitter.instruction("mov QWORD PTR [rbp - 64], r11");                       // keep the remaining pass budget across comparator calls

    emitter.label("__rt_array_multisort_boxed_outer");
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // clear the swapped flag for this bubble pass
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // begin with the first adjacent row pair
    emitter.label("__rt_array_multisort_boxed_inner");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the current left row index
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload the common row count
    emitter.instruction("sub r11, 1");                                          // the final row has no right-hand neighbor
    emitter.instruction("cmp r10, r11");                                        // has this pass compared every adjacent pair?
    emitter.instruction("jae __rt_array_multisort_boxed_pass_end");             // inspect whether another pass is required
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the primary array payload
    emitter.instruction("mov rdi, QWORD PTR [r11 + r10 * 8 + 24]");             // borrow the left primary Mixed cell
    emitter.instruction("mov rsi, QWORD PTR [r11 + r10 * 8 + 32]");             // borrow the right primary Mixed cell
    emitter.instruction("mov QWORD PTR [rbp - 48], rdi");                       // retain the left primary cell across comparisons
    emitter.instruction("mov QWORD PTR [rbp - 56], rsi");                       // retain the right primary cell across comparisons
    emitter.instruction("call __rt_php_compare_slots");                         // apply PHP ordering to the primary keys
    emitter.instruction("cmp rax, 0");                                          // classify the primary comparison result
    emitter.instruction("jg __rt_array_multisort_boxed_swap");                  // descending primary keys require a tandem move
    emitter.instruction("jl __rt_array_multisort_boxed_no_swap");               // ascending primary keys already determine the row order
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // recover the left row index for the secondary lookup
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // equal primary keys defer to the secondary array
    emitter.instruction("mov rdi, QWORD PTR [r11 + r10 * 8 + 24]");             // borrow the left secondary Mixed cell
    emitter.instruction("mov rsi, QWORD PTR [r11 + r10 * 8 + 32]");             // borrow the right secondary Mixed cell
    emitter.instruction("call __rt_php_compare_slots");                         // apply PHP ordering to the secondary keys
    emitter.instruction("cmp rax, 0");                                          // equal full tuples stay stable
    emitter.instruction("jle __rt_array_multisort_boxed_no_swap");              // ordered or equal secondary keys do not move

    // -- exchange both complete rows without changing Mixed cell ownership --
    emitter.label("__rt_array_multisort_boxed_swap");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // recover the left row index after comparator calls
    emitter.instruction("mov r11, QWORD PTR [rbp - 8]");                        // reload the primary array payload
    emitter.instruction("mov rdi, QWORD PTR [rbp - 48]");                       // reload the left primary cell owner
    emitter.instruction("mov rsi, QWORD PTR [rbp - 56]");                       // reload the right primary cell owner
    emitter.instruction("mov QWORD PTR [r11 + r10 * 8 + 24], rsi");             // transfer the right primary owner into the left slot
    emitter.instruction("mov QWORD PTR [r11 + r10 * 8 + 32], rdi");             // transfer the left primary owner into the right slot
    emitter.instruction("cmp r11, QWORD PTR [rbp - 16]");                       // the same reference must exchange each pair only once
    emitter.instruction("je __rt_array_multisort_boxed_swapped");               // skip the second exchange when the payloads coincide
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the secondary array payload
    emitter.instruction("mov rdi, QWORD PTR [r11 + r10 * 8 + 24]");             // load the left secondary cell owner
    emitter.instruction("mov rsi, QWORD PTR [r11 + r10 * 8 + 32]");             // load the right secondary cell owner
    emitter.instruction("mov QWORD PTR [r11 + r10 * 8 + 24], rsi");             // transfer the right secondary owner into the left slot
    emitter.instruction("mov QWORD PTR [r11 + r10 * 8 + 32], rdi");             // transfer the left secondary owner into the right slot
    emitter.label("__rt_array_multisort_boxed_swapped");
    emitter.instruction("mov QWORD PTR [rbp - 32], 1");                         // mark that this pass changed row order

    emitter.label("__rt_array_multisort_boxed_no_swap");
    emitter.instruction("add QWORD PTR [rbp - 40], 1");                         // advance to the next adjacent pair
    emitter.instruction("jmp __rt_array_multisort_boxed_inner");                // continue the current bubble pass
    emitter.label("__rt_array_multisort_boxed_pass_end");
    emitter.instruction("cmp QWORD PTR [rbp - 32], 0");                         // inspect whether this pass moved any row
    emitter.instruction("je __rt_array_multisort_boxed_done");                  // no row moved in this pass: every tuple is ordered
    emitter.instruction("sub QWORD PTR [rbp - 64], 1");                         // spend one pass
    emitter.instruction("jg __rt_array_multisort_boxed_outer");                 // repeat while the budget lasts; a NAN key stops here (#1353)
    emitter.label("__rt_array_multisort_boxed_done");
    emitter.instruction("mov eax, 1");                                          // report successful sorting, including empty arrays
    emitter.instruction("jmp __rt_array_multisort_boxed_return");               // share the balanced frame epilogue
    emitter.label("__rt_array_multisort_boxed_mismatch");
    emitter.instruction("xor eax, eax");                                        // report unequal lengths without moving any cell owner
    emitter.label("__rt_array_multisort_boxed_return");
    emitter.instruction("mov rsp, rbp");                                        // release all sorter state
    emitter.instruction("pop rbp");                                             // restore the caller's frame pointer
    emitter.instruction("ret");                                                 // return the status to codegen
}

/// Emits the generalized variadic multisort helper `__rt_array_multisort_n` and its comparator
/// thunks for the active target.
///
/// `__rt_array_multisort_n` receives a descriptor of N 24-byte entries — {payload pointer,
/// comparator pointer, reserved} — plus the entry count, validates that every payload reports the
/// same length, and bubble-sorts the rows in lockstep: adjacent rows are compared across the
/// arrays in descriptor order through each array's comparator, the first non-zero result decides,
/// and a full tie keeps the row order (stable, like php-src's `stable_sort_fallback`). A swap
/// exchanges the 8-byte slot words of the row pair in EVERY payload, which is kind-agnostic
/// because both raw integer slots and boxed Mixed cell pointers are one word wide. The pass
/// budget caps the sort at length-1 passes, mirroring the two-array helpers' NaN policy (#1353).
///
/// Comparator contract: x0/rdi = left slot ADDRESS, x1/rsi = right slot address, result
/// x0/rax = negative, zero or positive. Codegen picks each comparator from the receiver's
/// storage kind, sort flag and order, so the helper itself needs no flag dispatch.
pub fn emit_array_multisort_n(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_multisort_n_x86_64(emitter);
        emit_ms_comparators_x86_64(emitter);
        return;
    }
    emit_array_multisort_n_aarch64(emitter);
    emit_ms_comparators_aarch64(emitter);
}

/// AArch64 `__rt_array_multisort_n`: x0 = descriptor, x1 = count, x0 = 1 success / 0 mismatch.
fn emit_array_multisort_n_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_multisort_n (variadic lockstep sort) ---");
    emitter.label_global("__rt_array_multisort_n");
    emitter.instruction("sub sp, sp, #128");                                     // reserve sorter state and the saved frame record
    emitter.instruction("stp x29, x30, [sp, #96]");                             // preserve the caller across comparator calls
    emitter.instruction("add x29, sp, #96");                                    // establish an aligned helper frame
    emitter.instruction("str x0, [sp, #0]");                                    // retain the descriptor base
    emitter.instruction("str x1, [sp, #8]");                                    // retain the receiver count
    emitter.instruction("ldr x9, [x0]");                                        // x9 = first payload pointer
    emitter.instruction("ldr x9, [x9]");                                        // x9 = common row count from the payload header
    emitter.instruction("str x9, [sp, #16]");                                   // preserve the common length
    emitter.instruction("add x13, x0, #24");                                    // x13 = second descriptor entry
    emitter.instruction("mov x10, #1");                                         // x10 = entry index i = 1
    emitter.label("__rt_msn_size_loop");
    emitter.instruction("ldr x11, [sp, #8]");                                   // reload the receiver count
    emitter.instruction("cmp x10, x11");                                        // checked every remaining receiver?
    emitter.instruction("b.ge __rt_msn_size_done");                             // all lengths agree
    emitter.instruction("ldr x12, [x13]");                                      // x12 = this payload pointer
    emitter.instruction("ldr x12, [x12]");                                      // x12 = this payload's length
    emitter.instruction("ldr x14, [sp, #16]");                                  // reload the common length
    emitter.instruction("cmp x12, x14");                                        // PHP requires every sorted array to have equal length
    emitter.instruction("b.ne __rt_msn_mismatch");                              // reject before moving any slot owner
    emitter.instruction("add x13, x13, #24");                                   // advance to the next descriptor entry
    emitter.instruction("add x10, x10, #1");                                    // advance the entry index
    emitter.instruction("b __rt_msn_size_loop");                                // continue the length scan
    emitter.label("__rt_msn_size_done");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the common length
    emitter.instruction("cmp x9, #2");                                          // arrays shorter than 2 rows are already sorted
    emitter.instruction("b.lt __rt_msn_success");                               // nothing to sort
    emitter.instruction("sub x9, x9, #1");                                      // at most length - 1 passes order any consistent comparison
    emitter.instruction("str x9, [sp, #24]");                                   // keep the remaining pass budget across comparator calls
    emitter.label("__rt_msn_outer");
    emitter.instruction("str xzr, [sp, #32]");                                  // clear the swapped flag for this bubble pass
    emitter.instruction("str xzr, [sp, #40]");                                  // begin with the first adjacent row pair
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the descriptor base
    emitter.instruction("str x9, [sp, #56]");                                   // reset the compare walk to the first entry
    emitter.label("__rt_msn_inner");
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the left row index j
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the common row count
    emitter.instruction("sub x10, x10, #1");                                    // the final row has no right-hand neighbor
    emitter.instruction("cmp x9, x10");                                         // has this pass compared every adjacent pair?
    emitter.instruction("b.ge __rt_msn_pass_end");                              // inspect whether another pass is required
    emitter.instruction("str xzr, [sp, #48]");                                  // start the tuple comparison at the first array
    emitter.label("__rt_msn_cmp_loop");
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the array index i
    emitter.instruction("ldr x12, [sp, #8]");                                   // reload the receiver count
    emitter.instruction("cmp x11, x12");                                        // compared every array for this row pair?
    emitter.instruction("b.ge __rt_msn_no_swap");                               // a full tie keeps the row order (stable)
    emitter.instruction("ldr x13, [sp, #56]");                                  // reload the current descriptor entry
    emitter.instruction("ldr x14, [x13]");                                      // x14 = this array's payload pointer
    emitter.instruction("ldr x15, [x13, #8]");                                  // x15 = this array's comparator
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the left row index j
    emitter.instruction("add x9, x9, #3");                                      // slot byte offset = (j + 3) * 8 = 24 + 8j
    emitter.instruction("lsl x9, x9, #3");                                      // scale past the 24-byte payload header
    emitter.instruction("add x0, x14, x9");                                     // x0 = left slot address
    emitter.instruction("add x1, x0, #8");                                      // x1 = right slot address
    emitter.instruction("str x0, [sp, #64]");                                   // retain the left slot address for a possible swap
    emitter.instruction("str x1, [sp, #72]");                                   // retain the right slot address for a possible swap
    emitter.instruction("add x13, x13, #24");                                   // advance the compare walk to the next entry
    emitter.instruction("str x13, [sp, #56]");                                  // preserve it across the comparator call
    emitter.instruction("blr x15");                                             // r = comparator(left slot, right slot)
    emitter.instruction("cmp x0, #0");                                          // classify this array's comparison
    emitter.instruction("b.gt __rt_msn_do_swap");                               // left row sorts after right row: exchange them
    emitter.instruction("b.lt __rt_msn_no_swap");                               // left row sorts first: the pair is ordered
    emitter.instruction("ldr x11, [sp, #48]");                                  // equal keys defer to the next array
    emitter.instruction("add x11, x11, #1");                                    // advance the array index
    emitter.instruction("str x11, [sp, #48]");                                  // preserve it across the next comparator call
    emitter.instruction("b __rt_msn_cmp_loop");                                 // continue the tuple comparison
    emitter.label("__rt_msn_do_swap");
    emitter.instruction("ldr x13, [sp, #0]");                                   // restart the swap walk at the first entry
    emitter.instruction("str x13, [sp, #56]");                                  // preserve the walk pointer
    emitter.instruction("str xzr, [sp, #48]");                                  // swap every array, starting at index 0
    emitter.label("__rt_msn_swap_loop");
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the array index
    emitter.instruction("ldr x12, [sp, #8]");                                   // reload the receiver count
    emitter.instruction("cmp x11, x12");                                        // swapped every array's row pair?
    emitter.instruction("b.ge __rt_msn_swap_done");                             // the whole row moved in lockstep
    emitter.instruction("ldr x13, [sp, #56]");                                  // reload the current descriptor entry
    emitter.instruction("ldr x14, [x13]");                                      // x14 = this array's payload pointer
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the left row index j
    emitter.instruction("add x9, x9, #3");                                      // slot byte offset = 24 + 8j
    emitter.instruction("lsl x9, x9, #3");                                      // scale past the payload header
    emitter.instruction("add x9, x14, x9");                                     // x9 = left slot address
    emitter.instruction("ldr x10, [x9]");                                       // x10 = left slot word
    emitter.instruction("ldr x11, [x9, #8]");                                   // x11 = right slot word
    emitter.instruction("str x11, [x9]");                                       // transfer the right word into the left slot
    emitter.instruction("str x10, [x9, #8]");                                   // transfer the left word into the right slot
    emitter.instruction("add x13, x13, #24");                                   // advance the swap walk
    emitter.instruction("str x13, [sp, #56]");                                  // preserve the walk pointer
    emitter.instruction("ldr x11, [sp, #48]");                                  // reload the array index
    emitter.instruction("add x11, x11, #1");                                    // advance to the next array
    emitter.instruction("str x11, [sp, #48]");                                  // preserve the index
    emitter.instruction("b __rt_msn_swap_loop");                                // continue the lockstep swap
    emitter.label("__rt_msn_swap_done");
    emitter.instruction("mov x9, #1");                                          // mark that this pass changed row order
    emitter.instruction("str x9, [sp, #32]");                                   // preserve the flag across later comparisons
    emitter.label("__rt_msn_no_swap");
    emitter.instruction("ldr x9, [sp, #40]");                                   // reload the completed left row index
    emitter.instruction("add x9, x9, #1");                                      // advance to the next adjacent pair
    emitter.instruction("str x9, [sp, #40]");                                   // preserve the next index
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the descriptor base
    emitter.instruction("str x9, [sp, #56]");                                   // reset the compare walk for the next pair
    emitter.instruction("b __rt_msn_inner");                                    // continue the current bubble pass
    emitter.label("__rt_msn_pass_end");
    emitter.instruction("ldr x9, [sp, #32]");                                   // inspect whether this pass moved any row
    emitter.instruction("cbz x9, __rt_msn_success");                            // no row moved: every tuple is ordered
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the remaining pass budget
    emitter.instruction("subs x9, x9, #1");                                     // spend one pass
    emitter.instruction("str x9, [sp, #24]");                                   // keep the remaining budget
    emitter.instruction("b.gt __rt_msn_outer");                                 // repeat while the budget lasts; a NAN key stops here (#1353)
    emitter.instruction("b __rt_msn_success");                                  // budget exhausted: report the order reached
    emitter.label("__rt_msn_mismatch");
    emitter.instruction("mov x0, #0");                                          // report unequal lengths without moving any slot owner
    emitter.instruction("b __rt_msn_return");                                   // share the balanced frame epilogue
    emitter.label("__rt_msn_success");
    emitter.instruction("mov x0, #1");                                          // report successful sorting, including empty arrays
    emitter.label("__rt_msn_return");
    emitter.instruction("ldp x29, x30, [sp, #96]");                             // restore the caller's frame and continuation
    emitter.instruction("add sp, sp, #128");                                    // release all sorter state
    emitter.instruction("ret");                                                 // return the status to codegen
}

/// AArch64 comparator thunks for the generalized multisort helper.
///
/// Every thunk takes slot ADDRESSES in x0/x1 and returns a three-way result in x0. Integer
/// thunks compare raw slot words; boxed thunks dereference the slots to Mixed cells first.
/// Descending thunks negate the ascending result, matching php-src's reverse comparators.
fn emit_ms_comparators_aarch64(emitter: &mut Emitter) {
    // -- raw integer slots, ascending and descending --
    for (label, neg_label, pos_label, flip) in [
        ("__rt_ms_cmp_int_asc", "__rt_ms_cmp_int_asc_neg", "__rt_ms_cmp_int_asc_pos", false),
        ("__rt_ms_cmp_int_desc", "__rt_ms_cmp_int_desc_neg", "__rt_ms_cmp_int_desc_pos", true),
    ] {
        emitter.blank();
        emitter.comment(&format!("--- runtime: {label} ---"));
        emitter.label_global(label);
        emitter.instruction("ldr x9, [x0]");                                        // x9 = left slot word
        emitter.instruction("ldr x10, [x1]");                                       // x10 = right slot word
        emitter.instruction("cmp x9, x10");                                         // compare the raw integer keys
        if flip {
            emitter.instruction(&format!("b.gt {neg_label}"));                      // descending: a larger left key sorts first
            emitter.instruction(&format!("b.lt {pos_label}"));                      // descending: a smaller left key sorts last
        } else {
            emitter.instruction(&format!("b.lt {neg_label}"));                      // ascending: a smaller left key sorts first
            emitter.instruction(&format!("b.gt {pos_label}"));                      // ascending: a larger left key sorts last
        }
        emitter.instruction("mov x0, #0");                                          // equal keys compare equal
        emitter.instruction("ret");                                                 // return the three-way result
        emitter.label(neg_label);
        emitter.instruction("mov x0, #-1");                                         // the left key sorts first
        emitter.instruction("ret");                                                 // return -1
        emitter.label(pos_label);
        emitter.instruction("mov x0, #1");                                          // the left key sorts last
        emitter.instruction("ret");                                                 // return +1
    }

    // -- boxed Mixed cells under SORT_REGULAR: tail-call the shared PHP comparators --
    for (label, target) in [
        ("__rt_ms_cmp_boxed_regular_asc", "__rt_php_compare_slots"),
        ("__rt_ms_cmp_boxed_regular_desc", "__rt_php_compare_slots_desc"),
    ] {
        emitter.blank();
        emitter.comment(&format!("--- runtime: {label} ---"));
        emitter.label_global(label);
        emitter.instruction("ldr x0, [x0]");                                        // dereference the left slot to its Mixed cell
        emitter.instruction("ldr x1, [x1]");                                        // dereference the right slot to its Mixed cell
        emitter.instruction(&format!("b {target}"));                                // tail-call the shared PHP ordering
    }

    // -- boxed Mixed cells under SORT_NUMERIC: zval_get_double threeway compare --
    for (label, flip) in [
        ("__rt_ms_cmp_boxed_numeric_asc", false),
        ("__rt_ms_cmp_boxed_numeric_desc", true),
    ] {
        let stem = label.trim_start_matches("__rt_ms_cmp_boxed_numeric_");
        emitter.blank();
        emitter.comment(&format!("--- runtime: {label} ---"));
        emitter.label_global(label);
        emitter.instruction("sub sp, sp, #64");                                     // reserve the frame and the parked double
        emitter.instruction("stp x29, x30, [sp, #48]");                             // preserve the caller across the casts
        emitter.instruction("add x29, sp, #48");                                    // establish an aligned helper frame
        emitter.instruction("ldr x0, [x0]");                                        // dereference the left slot to its Mixed cell
        emitter.instruction("str x1, [sp, #0]");                                    // retain the right slot address across the first cast
        emitter.instruction("bl __rt_mixed_cast_float");                            // d0 = zval_get_double(left)
        emitter.instruction("str d0, [sp, #8]");                                    // park the left double across the second cast
        emitter.instruction("ldr x0, [sp, #0]");                                    // reload the right slot address
        emitter.instruction("ldr x0, [x0]");                                        // dereference the right slot to its Mixed cell
        emitter.instruction("bl __rt_mixed_cast_float");                            // d0 = zval_get_double(right)
        emitter.instruction("ldr d1, [sp, #8]");                                    // reload the left double
        emitter.instruction("fcmp d1, d0");                                         // ZEND_THREEWAY_COMPARE(left, right)
        emitter.instruction(&format!("b.eq __rt_ms_num_{stem}_zero"));              // equal doubles compare equal
        emitter.instruction(&format!("b.vs __rt_ms_num_{stem}_pos"));               // a NaN involved compares greater, per ZEND_THREEWAY_COMPARE
        emitter.instruction(&format!("b.mi __rt_ms_num_{stem}_neg"));               // an ordered smaller left double sorts first
        emitter.instruction("mov x0, #1");                                          // an ordered larger left double sorts last
        emitter.instruction(&format!("b __rt_ms_num_{stem}_done"));                 // share the epilogue
        emitter.label(&format!("__rt_ms_num_{stem}_zero"));
        emitter.instruction("mov x0, #0");                                          // equal keys compare equal
        emitter.instruction(&format!("b __rt_ms_num_{stem}_done"));                 // share the epilogue
        emitter.label(&format!("__rt_ms_num_{stem}_neg"));
        emitter.instruction(if flip { "mov x0, #1" } else { "mov x0, #-1" });       // descending negates the result
        emitter.instruction(&format!("b __rt_ms_num_{stem}_done"));                 // share the epilogue
        emitter.label(&format!("__rt_ms_num_{stem}_pos"));
        emitter.instruction(if flip { "mov x0, #-1" } else { "mov x0, #1" });       // descending negates the result
        emitter.label(&format!("__rt_ms_num_{stem}_done"));
        emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore the caller's frame
        emitter.instruction("add sp, sp, #64");                                     // release the helper frame
        emitter.instruction("ret");                                                 // return the three-way result
    }

    // -- boxed Mixed cells under SORT_STRING: cast both to string, binary compare --
    for (label, flip) in [
        ("__rt_ms_cmp_boxed_string_asc", false),
        ("__rt_ms_cmp_boxed_string_desc", true),
    ] {
        let stem = label.trim_start_matches("__rt_ms_cmp_boxed_string_");
        emitter.blank();
        emitter.comment(&format!("--- runtime: {label} ---"));
        emitter.label_global(label);
        emitter.instruction("sub sp, sp, #96");                                     // reserve the frame and both string pairs
        emitter.instruction("stp x29, x30, [sp, #80]");                             // preserve the caller across the casts
        emitter.instruction("add x29, sp, #80");                                    // establish an aligned helper frame
        emitter.instruction("ldr x0, [x0]");                                        // dereference the left slot to its Mixed cell
        emitter.instruction("str x1, [sp, #0]");                                    // retain the right slot address across the left cast
        emitter.instruction("bl __rt_mixed_cast_string");                           // x1/x2 = left string, x15 = owned flag
        emitter.instruction("str x1, [sp, #8]");                                    // park the left string pointer
        emitter.instruction("str x2, [sp, #16]");                                   // park the left string length
        emitter.instruction("str x15, [sp, #24]");                                  // park the left ownership flag
        emitter.instruction(&format!("cbnz x15, __rt_ms_str_{stem}_left_owned"));   // an owned result needs no persistence
        emitter.instruction("bl __rt_str_persist");                                 // copy a borrowed result into an owned block
        emitter.instruction("str x1, [sp, #8]");                                    // park the persisted left pointer
        emitter.label(&format!("__rt_ms_str_{stem}_left_owned"));
        emitter.instruction("ldr x0, [sp, #0]");                                    // reload the right slot address
        emitter.instruction("ldr x0, [x0]");                                        // dereference the right slot to its Mixed cell
        emitter.instruction("bl __rt_mixed_cast_string");                           // x1/x2 = right string, x15 = owned flag
        emitter.instruction("str x1, [sp, #32]");                                   // park the right string pointer
        emitter.instruction("str x2, [sp, #40]");                                   // park the right string length
        emitter.instruction("str x15, [sp, #48]");                                  // park the right ownership flag
        emitter.instruction(&format!("cbnz x15, __rt_ms_str_{stem}_right_owned"));  // an owned result needs no persistence
        emitter.instruction("bl __rt_str_persist");                                 // copy a borrowed result into an owned block
        emitter.instruction("str x1, [sp, #32]");                                   // park the persisted right pointer
        emitter.label(&format!("__rt_ms_str_{stem}_right_owned"));
        emitter.instruction("ldr x1, [sp, #8]");                                    // x1 = left string pointer
        emitter.instruction("ldr x2, [sp, #16]");                                   // x2 = left string length
        emitter.instruction("ldr x3, [sp, #32]");                                   // x3 = right string pointer
        emitter.instruction("ldr x4, [sp, #40]");                                   // x4 = right string length
        emitter.instruction("bl __rt_strcmp");                                      // x0 = binary-safe byte comparison
        emitter.instruction("str x0, [sp, #56]");                                   // park the comparison across the releases
        emitter.instruction("ldr x0, [sp, #8]");                                    // reload the left string block
        emitter.instruction("bl __rt_heap_free");                                   // release the left owner (ignores non-blocks)
        emitter.instruction("ldr x0, [sp, #32]");                                   // reload the right string block
        emitter.instruction("bl __rt_heap_free");                                   // release the right owner (ignores non-blocks)
        emitter.instruction("ldr x0, [sp, #56]");                                   // reload the comparison result
        emitter.instruction("cmp x0, #0");                                          // normalize the byte difference to three-way
        emitter.instruction(&format!("b.lt __rt_ms_str_{stem}_neg"));               // the left string sorts first
        emitter.instruction(&format!("b.gt __rt_ms_str_{stem}_pos"));               // the left string sorts last
        emitter.instruction("mov x0, #0");                                          // equal strings compare equal
        emitter.instruction(&format!("b __rt_ms_str_{stem}_done"));                 // share the epilogue
        emitter.label(&format!("__rt_ms_str_{stem}_neg"));
        emitter.instruction(if flip { "mov x0, #1" } else { "mov x0, #-1" });       // descending negates the result
        emitter.instruction(&format!("b __rt_ms_str_{stem}_done"));                 // share the epilogue
        emitter.label(&format!("__rt_ms_str_{stem}_pos"));
        emitter.instruction(if flip { "mov x0, #-1" } else { "mov x0, #1" });       // descending negates the result
        emitter.label(&format!("__rt_ms_str_{stem}_done"));
        emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore the caller's frame
        emitter.instruction("add sp, sp, #96");                                     // release the helper frame
        emitter.instruction("ret");                                                 // return the three-way result
    }
}

/// x86_64 System V `__rt_array_multisort_n`: rdi = descriptor, rsi = count, rax = status.
///
/// Mirrors the AArch64 helper exactly: same descriptor layout, same lockstep bubble sort, same
/// pass budget and stability rules, with frame slots addressed through rbp.
fn emit_array_multisort_n_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_multisort_n (variadic lockstep sort) ---");
    emitter.label_global("__rt_array_multisort_n");
    emitter.instruction("push rbp");                                            // preserve the caller's frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame across comparator calls
    emitter.instruction("sub rsp, 96");                                         // reserve sorter state with SysV call alignment
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // retain the descriptor base
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // retain the receiver count
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // r9 = first payload pointer
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // r9 = common row count from the payload header
    emitter.instruction("mov QWORD PTR [rbp - 24], r9");                        // preserve the common length
    emitter.instruction("lea r13, [rdi + 24]");                                 // r13 = second descriptor entry
    emitter.instruction("mov r10d, 1");                                         // r10 = entry index i = 1
    emitter.label("__rt_msn_size_loop");
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload the receiver count
    emitter.instruction("cmp r10, r11");                                        // checked every remaining receiver?
    emitter.instruction("jge __rt_msn_size_done");                              // all lengths agree
    emitter.instruction("mov r12, QWORD PTR [r13]");                            // r12 = this payload pointer
    emitter.instruction("mov r12, QWORD PTR [r12]");                            // r12 = this payload's length
    emitter.instruction("mov r14, QWORD PTR [rbp - 24]");                       // reload the common length
    emitter.instruction("cmp r12, r14");                                        // PHP requires every sorted array to have equal length
    emitter.instruction("jne __rt_msn_mismatch");                               // reject before moving any slot owner
    emitter.instruction("add r13, 24");                                         // advance to the next descriptor entry
    emitter.instruction("add r10, 1");                                          // advance the entry index
    emitter.instruction("jmp __rt_msn_size_loop");                              // continue the length scan
    emitter.label("__rt_msn_size_done");
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // reload the common length
    emitter.instruction("cmp r9, 2");                                           // arrays shorter than 2 rows are already sorted
    emitter.instruction("jl __rt_msn_success");                                 // nothing to sort
    emitter.instruction("lea r9, [r9 - 1]");                                    // at most length - 1 passes order any consistent comparison
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // keep the remaining pass budget across comparator calls
    emitter.label("__rt_msn_outer");
    emitter.instruction("mov QWORD PTR [rbp - 40], 0");                         // clear the swapped flag for this bubble pass
    emitter.instruction("mov QWORD PTR [rbp - 48], 0");                         // begin with the first adjacent row pair
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the descriptor base
    emitter.instruction("mov QWORD PTR [rbp - 64], r9");                        // reset the compare walk to the first entry
    emitter.label("__rt_msn_inner");
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload the left row index j
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the common row count
    emitter.instruction("lea r10, [r10 - 1]");                                  // the final row has no right-hand neighbor
    emitter.instruction("cmp r9, r10");                                         // has this pass compared every adjacent pair?
    emitter.instruction("jge __rt_msn_pass_end");                               // inspect whether another pass is required
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // start the tuple comparison at the first array
    emitter.label("__rt_msn_cmp_loop");
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the array index i
    emitter.instruction("mov r12, QWORD PTR [rbp - 16]");                       // reload the receiver count
    emitter.instruction("cmp r11, r12");                                        // compared every array for this row pair?
    emitter.instruction("jge __rt_msn_no_swap");                                // a full tie keeps the row order (stable)
    emitter.instruction("mov r13, QWORD PTR [rbp - 64]");                       // reload the current descriptor entry
    emitter.instruction("mov r14, QWORD PTR [r13]");                            // r14 = this array's payload pointer
    emitter.instruction("mov r11, QWORD PTR [r13 + 8]");                        // r11 = this array's comparator
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload the left row index j
    emitter.instruction("lea r9, [r9 + 3]");                                    // slot byte offset = (j + 3) * 8 = 24 + 8j
    emitter.instruction("shl r9, 3");                                           // scale past the 24-byte payload header
    emitter.instruction("lea rdi, [r14 + r9]");                                 // rdi = left slot address
    emitter.instruction("lea rsi, [rdi + 8]");                                  // rsi = right slot address
    emitter.instruction("mov QWORD PTR [rbp - 72], rdi");                       // retain the left slot address for a possible swap
    emitter.instruction("mov QWORD PTR [rbp - 80], rsi");                       // retain the right slot address for a possible swap
    emitter.instruction("add r13, 24");                                         // advance the compare walk to the next entry
    emitter.instruction("mov QWORD PTR [rbp - 64], r13");                       // preserve it across the comparator call
    emitter.instruction("call r11");                                            // r = comparator(left slot, right slot)
    emitter.instruction("cmp rax, 0");                                          // classify this array's comparison
    emitter.instruction("jg __rt_msn_do_swap");                                 // left row sorts after right row: exchange them
    emitter.instruction("jl __rt_msn_no_swap");                                 // left row sorts first: the pair is ordered
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // equal keys defer to the next array
    emitter.instruction("add r11, 1");                                          // advance the array index
    emitter.instruction("mov QWORD PTR [rbp - 56], r11");                       // preserve it across the next comparator call
    emitter.instruction("jmp __rt_msn_cmp_loop");                               // continue the tuple comparison
    emitter.label("__rt_msn_do_swap");
    emitter.instruction("mov r13, QWORD PTR [rbp - 8]");                        // restart the swap walk at the first entry
    emitter.instruction("mov QWORD PTR [rbp - 64], r13");                       // preserve the walk pointer
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // swap every array, starting at index 0
    emitter.label("__rt_msn_swap_loop");
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the array index
    emitter.instruction("mov r12, QWORD PTR [rbp - 16]");                       // reload the receiver count
    emitter.instruction("cmp r11, r12");                                        // swapped every array's row pair?
    emitter.instruction("jge __rt_msn_swap_done");                              // the whole row moved in lockstep
    emitter.instruction("mov r13, QWORD PTR [rbp - 64]");                       // reload the current descriptor entry
    emitter.instruction("mov r14, QWORD PTR [r13]");                            // r14 = this array's payload pointer
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload the left row index j
    emitter.instruction("lea r9, [r9 + 3]");                                    // slot byte offset = 24 + 8j
    emitter.instruction("shl r9, 3");                                           // scale past the payload header
    emitter.instruction("lea r9, [r14 + r9]");                                  // r9 = left slot address
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // r10 = left slot word
    emitter.instruction("mov r11, QWORD PTR [r9 + 8]");                         // r11 = right slot word
    emitter.instruction("mov QWORD PTR [r9], r11");                             // transfer the right word into the left slot
    emitter.instruction("mov QWORD PTR [r9 + 8], r10");                         // transfer the left word into the right slot
    emitter.instruction("add r13, 24");                                         // advance the swap walk
    emitter.instruction("mov QWORD PTR [rbp - 64], r13");                       // preserve the walk pointer
    emitter.instruction("mov r11, QWORD PTR [rbp - 56]");                       // reload the array index
    emitter.instruction("add r11, 1");                                          // advance to the next array
    emitter.instruction("mov QWORD PTR [rbp - 56], r11");                       // preserve the index
    emitter.instruction("jmp __rt_msn_swap_loop");                              // continue the lockstep swap
    emitter.label("__rt_msn_swap_done");
    emitter.instruction("mov r9, 1");                                           // mark that this pass changed row order
    emitter.instruction("mov QWORD PTR [rbp - 40], r9");                        // preserve the flag across later comparisons
    emitter.label("__rt_msn_no_swap");
    emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                        // reload the completed left row index
    emitter.instruction("add r9, 1");                                           // advance to the next adjacent pair
    emitter.instruction("mov QWORD PTR [rbp - 48], r9");                        // preserve the next index
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the descriptor base
    emitter.instruction("mov QWORD PTR [rbp - 64], r9");                        // reset the compare walk for the next pair
    emitter.instruction("jmp __rt_msn_inner");                                  // continue the current bubble pass
    emitter.label("__rt_msn_pass_end");
    emitter.instruction("mov r9, QWORD PTR [rbp - 40]");                        // inspect whether this pass moved any row
    emitter.instruction("cmp r9, 0");                                           // did any swap happen this pass?
    emitter.instruction("je __rt_msn_success");                                 // no row moved: every tuple is ordered
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // reload the remaining pass budget
    emitter.instruction("sub r9, 1");                                           // spend one pass
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // keep the remaining budget
    emitter.instruction("jg __rt_msn_outer");                                   // repeat while the budget lasts; a NAN key stops here (#1353)
    emitter.instruction("jmp __rt_msn_success");                                // budget exhausted: report the order reached
    emitter.label("__rt_msn_mismatch");
    emitter.instruction("xor eax, eax");                                        // report unequal lengths without moving any slot owner
    emitter.instruction("jmp __rt_msn_return");                                 // share the balanced frame epilogue
    emitter.label("__rt_msn_success");
    emitter.instruction("mov eax, 1");                                          // report successful sorting, including empty arrays
    emitter.label("__rt_msn_return");
    emitter.instruction("mov rsp, rbp");                                        // release all sorter state
    emitter.instruction("pop rbp");                                             // restore the caller's frame pointer
    emitter.instruction("ret");                                                 // return the status to codegen
}

/// x86_64 System V comparator thunks for the generalized multisort helper.
///
/// Every thunk takes slot ADDRESSES in rdi/rsi and returns a three-way result in rax, mirroring
/// the AArch64 thunks: raw integer words, shared PHP comparators for SORT_REGULAR, zval_get_double
/// threeway compares for SORT_NUMERIC (NaN compares greater, per ZEND_THREEWAY_COMPARE), and
/// cast-to-string binary compares for SORT_STRING with balanced ownership.
fn emit_ms_comparators_x86_64(emitter: &mut Emitter) {
    // -- raw integer slots, ascending and descending --
    for (label, neg_label, pos_label, flip) in [
        ("__rt_ms_cmp_int_asc", "__rt_ms_cmp_int_asc_neg", "__rt_ms_cmp_int_asc_pos", false),
        ("__rt_ms_cmp_int_desc", "__rt_ms_cmp_int_desc_neg", "__rt_ms_cmp_int_desc_pos", true),
    ] {
        emitter.blank();
        emitter.comment(&format!("--- runtime: {label} ---"));
        emitter.label_global(label);
        emitter.instruction("mov r9, QWORD PTR [rdi]");                             // r9 = left slot word
        emitter.instruction("mov r10, QWORD PTR [rsi]");                            // r10 = right slot word
        emitter.instruction("cmp r9, r10");                                         // compare the raw integer keys
        if flip {
            emitter.instruction(&format!("jg {neg_label}"));                        // descending: a larger left key sorts first
            emitter.instruction(&format!("jl {pos_label}"));                        // descending: a smaller left key sorts last
        } else {
            emitter.instruction(&format!("jl {neg_label}"));                        // ascending: a smaller left key sorts first
            emitter.instruction(&format!("jg {pos_label}"));                        // ascending: a larger left key sorts last
        }
        emitter.instruction("xor eax, eax");                                        // equal keys compare equal
        emitter.instruction("ret");                                                 // return the three-way result
        emitter.label(neg_label);
        emitter.instruction("mov rax, -1");                                         // the left key sorts first
        emitter.instruction("ret");                                                 // return -1
        emitter.label(pos_label);
        emitter.instruction("mov rax, 1");                                          // the left key sorts last
        emitter.instruction("ret");                                                 // return +1
    }

    // -- boxed Mixed cells under SORT_REGULAR: tail-call the shared PHP comparators --
    for (label, target) in [
        ("__rt_ms_cmp_boxed_regular_asc", "__rt_php_compare_slots"),
        ("__rt_ms_cmp_boxed_regular_desc", "__rt_php_compare_slots_desc"),
    ] {
        emitter.blank();
        emitter.comment(&format!("--- runtime: {label} ---"));
        emitter.label_global(label);
        emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // dereference the left slot to its Mixed cell
        emitter.instruction("mov rsi, QWORD PTR [rsi]");                            // dereference the right slot to its Mixed cell
        emitter.instruction(&format!("jmp {target}"));                              // tail-call the shared PHP ordering
    }

    // -- boxed Mixed cells under SORT_NUMERIC: zval_get_double threeway compare --
    for (label, flip) in [
        ("__rt_ms_cmp_boxed_numeric_asc", false),
        ("__rt_ms_cmp_boxed_numeric_desc", true),
    ] {
        let stem = label.trim_start_matches("__rt_ms_cmp_boxed_numeric_");
        emitter.blank();
        emitter.comment(&format!("--- runtime: {label} ---"));
        emitter.label_global(label);
        emitter.instruction("push rbp");                                            // preserve the caller's frame pointer
        emitter.instruction("mov rbp, rsp");                                        // establish a stable frame across the casts
        emitter.instruction("sub rsp, 32");                                         // reserve the parked double with call alignment
        emitter.instruction("mov rax, QWORD PTR [rdi]");                            // dereference the left slot to its Mixed cell in rax (cast input)
        emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // retain the right slot address across the first cast
        emitter.instruction("call __rt_mixed_cast_float");                          // xmm0 = zval_get_double(left)
        emitter.instruction("movsd QWORD PTR [rbp - 16], xmm0");                    // park the left double across the second cast
        emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the right slot address into rax
        emitter.instruction("mov rax, QWORD PTR [rax]");                            // dereference the right slot to its Mixed cell in rax (cast input)
        emitter.instruction("call __rt_mixed_cast_float");                          // xmm0 = zval_get_double(right)
        emitter.instruction("movsd xmm1, QWORD PTR [rbp - 16]");                    // reload the left double
        emitter.instruction("ucomisd xmm1, xmm0");                                  // ZEND_THREEWAY_COMPARE(left, right)
        emitter.instruction(&format!("je __rt_ms_num_{stem}_zero"));                // equal doubles compare equal
        emitter.instruction(&format!("jp __rt_ms_num_{stem}_pos"));                 // a NaN involved compares greater, per ZEND_THREEWAY_COMPARE
        emitter.instruction(&format!("jb __rt_ms_num_{stem}_neg"));                 // an ordered smaller left double sorts first
        emitter.instruction("mov rax, 1");                                          // an ordered larger left double sorts last
        emitter.instruction(&format!("jmp __rt_ms_num_{stem}_done"));               // share the epilogue
        emitter.label(&format!("__rt_ms_num_{stem}_zero"));
        emitter.instruction("xor eax, eax");                                        // equal keys compare equal
        emitter.instruction(&format!("jmp __rt_ms_num_{stem}_done"));               // share the epilogue
        emitter.label(&format!("__rt_ms_num_{stem}_neg"));
        emitter.instruction(if flip { "mov rax, 1" } else { "mov rax, -1" });       // descending negates the result
        emitter.instruction(&format!("jmp __rt_ms_num_{stem}_done"));               // share the epilogue
        emitter.label(&format!("__rt_ms_num_{stem}_pos"));
        emitter.instruction(if flip { "mov rax, -1" } else { "mov rax, 1" });       // descending negates the result
        emitter.label(&format!("__rt_ms_num_{stem}_done"));
        emitter.instruction("mov rsp, rbp");                                        // release the helper frame
        emitter.instruction("pop rbp");                                             // restore the caller's frame pointer
        emitter.instruction("ret");                                                 // return the three-way result
    }

    // -- boxed Mixed cells under SORT_STRING: cast both to string, binary compare --
    for (label, flip) in [
        ("__rt_ms_cmp_boxed_string_asc", false),
        ("__rt_ms_cmp_boxed_string_desc", true),
    ] {
        let stem = label.trim_start_matches("__rt_ms_cmp_boxed_string_");
        emitter.blank();
        emitter.comment(&format!("--- runtime: {label} ---"));
        emitter.label_global(label);
        emitter.instruction("push rbp");                                            // preserve the caller's frame pointer
        emitter.instruction("mov rbp, rsp");                                        // establish a stable frame across the casts
        emitter.instruction("sub rsp, 64");                                         // reserve both string pairs with call alignment
        emitter.instruction("mov rax, QWORD PTR [rdi]");                            // dereference the left slot to its Mixed cell in rax (cast input)
        emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // retain the right slot address across the left cast
        emitter.instruction("call __rt_mixed_cast_string");                         // rax/rdx = left string, r11 = owned flag
        emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // park the left string pointer
        emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // park the left string length
        emitter.instruction("mov QWORD PTR [rbp - 32], r11");                       // park the left ownership flag
        emitter.instruction("test r11, r11");                                       // did the cast hand back an owned block?
        emitter.instruction(&format!("jnz __rt_ms_str_{stem}_left_owned"));         // an owned result needs no persistence
        emitter.instruction("call __rt_str_persist");                               // copy a borrowed result into an owned block (rax/rdx in place)
        emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // park the persisted left pointer
        emitter.label(&format!("__rt_ms_str_{stem}_left_owned"));
        emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the right slot address into rax
        emitter.instruction("mov rax, QWORD PTR [rax]");                            // dereference the right slot to its Mixed cell in rax (cast input)
        emitter.instruction("call __rt_mixed_cast_string");                         // rax/rdx = right string, r11 = owned flag
        emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // park the right string pointer
        emitter.instruction("mov QWORD PTR [rbp - 48], rdx");                       // park the right string length
        emitter.instruction("mov QWORD PTR [rbp - 56], r11");                       // park the right ownership flag
        emitter.instruction("test r11, r11");                                       // did the cast hand back an owned block?
        emitter.instruction(&format!("jnz __rt_ms_str_{stem}_right_owned"));        // an owned result needs no persistence
        emitter.instruction("call __rt_str_persist");                               // copy a borrowed result into an owned block (rax/rdx in place)
        emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // park the persisted right pointer
        emitter.label(&format!("__rt_ms_str_{stem}_right_owned"));
        emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // rdi = left string pointer
        emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // rsi = left string length
        emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // rdx = right string pointer
        emitter.instruction("mov rcx, QWORD PTR [rbp - 48]");                       // rcx = right string length
        emitter.instruction("call __rt_strcmp");                                    // rax = binary-safe byte comparison
        emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // park the comparison across the releases
        emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // reload the left string block
        emitter.instruction("call __rt_heap_free");                                 // release the left owner (ignores non-blocks)
        emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the right string block
        emitter.instruction("call __rt_heap_free");                                 // release the right owner (ignores non-blocks)
        emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // reload the comparison result
        emitter.instruction("cmp rax, 0");                                          // normalize the byte difference to three-way
        emitter.instruction(&format!("jl __rt_ms_str_{stem}_neg"));                 // the left string sorts first
        emitter.instruction(&format!("jg __rt_ms_str_{stem}_pos"));                 // the left string sorts last
        emitter.instruction("xor eax, eax");                                        // equal strings compare equal
        emitter.instruction(&format!("jmp __rt_ms_str_{stem}_done"));               // share the epilogue
        emitter.label(&format!("__rt_ms_str_{stem}_neg"));
        emitter.instruction(if flip { "mov rax, 1" } else { "mov rax, -1" });       // descending negates the result
        emitter.instruction(&format!("jmp __rt_ms_str_{stem}_done"));               // share the epilogue
        emitter.label(&format!("__rt_ms_str_{stem}_pos"));
        emitter.instruction(if flip { "mov rax, -1" } else { "mov rax, 1" });       // descending negates the result
        emitter.label(&format!("__rt_ms_str_{stem}_done"));
        emitter.instruction("mov rsp, rbp");                                        // release the helper frame
        emitter.instruction("pop rbp");                                             // restore the caller's frame pointer
        emitter.instruction("ret");                                                 // return the three-way result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Every supported target emits tuple comparison, length rejection and ownership-neutral swaps.
    #[test]
    fn boxed_multisort_emits_complete_two_array_semantics_on_every_target() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_array_multisort(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_array_multisort_boxed:"), "{name}");
            assert!(asm.matches("__rt_php_compare_slots").count() >= 2, "{name}");
            assert!(asm.contains("__rt_array_multisort_boxed_mismatch"), "{name}");
            assert!(asm.contains("__rt_array_multisort_mismatch"), "{name}");
            if name == "linux-x86_64" {
                assert!(asm.contains("je __rt_array_multisort_swapped"), "{name}");
                assert!(asm.contains("je __rt_array_multisort_boxed_swapped"), "{name}");
                assert!(asm.contains("mov QWORD PTR [r11 + r10 * 8 + 24], rsi"), "{name}");
                assert!(asm.contains("mov QWORD PTR [r11 + r10 * 8 + 32], rdi"), "{name}");
            } else {
                assert!(asm.contains("b.eq __rt_array_multisort_swapped"), "{name}");
                assert!(asm.contains("b.eq __rt_array_multisort_boxed_swapped"), "{name}");
                assert!(asm.contains("str x13, [x11, x9, lsl #3]"), "{name}");
                assert!(asm.contains("str x12, [x11, x10, lsl #3]"), "{name}");
            }
        }
    }

    /// Every supported target emits the generalized variadic helper with its length scan,
    /// mismatch exit, bubble passes and all eight per-kind comparator thunks.
    #[test]
    fn variadic_multisort_n_emits_descriptor_sorter_and_comparators_on_every_target() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit_array_multisort_n(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_array_multisort_n:"), "{name}");
            // -- the length scan rejects inconsistent sizes before any slot moves --
            assert!(asm.contains("__rt_msn_size_loop:"), "{name}");
            assert!(asm.contains("__rt_msn_mismatch:"), "{name}");
            assert!(asm.contains("__rt_msn_success:"), "{name}");
            // -- the lockstep bubble pass and its per-entry compare walk --
            assert!(asm.contains("__rt_msn_outer:"), "{name}");
            assert!(asm.contains("__rt_msn_inner:"), "{name}");
            assert!(asm.contains("__rt_msn_cmp_loop:"), "{name}");
            assert!(asm.contains("__rt_msn_do_swap:"), "{name}");
            // -- every comparator thunk the codegen descriptor can name --
            for label in [
                "__rt_ms_cmp_int_asc:",
                "__rt_ms_cmp_int_desc:",
                "__rt_ms_cmp_boxed_regular_asc:",
                "__rt_ms_cmp_boxed_regular_desc:",
                "__rt_ms_cmp_boxed_numeric_asc:",
                "__rt_ms_cmp_boxed_numeric_desc:",
                "__rt_ms_cmp_boxed_string_asc:",
                "__rt_ms_cmp_boxed_string_desc:",
            ] {
                assert!(asm.contains(label), "{name}: missing {label}");
            }
            if name == "linux-x86_64" {
                assert!(asm.contains("push rbp"), "{name}");
                assert!(asm.contains("mov QWORD PTR [rbp - 8], rdi"), "{name}");
                assert!(asm.contains("jne __rt_msn_mismatch"), "{name}");
            } else {
                assert!(asm.contains("stp x29, x30, [sp, #96]"), "{name}");
                assert!(asm.contains("str x0, [sp, #0]"), "{name}");
                assert!(asm.contains("b.ne __rt_msn_mismatch"), "{name}");
            }
        }
    }
}
