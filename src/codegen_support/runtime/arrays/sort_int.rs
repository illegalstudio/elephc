//! Purpose:
//! Emits the `__rt_rsort_int`, `__rt_sort_int` runtime helper assembly for sort int.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The algorithm is a stable bottom-up merge sort over 8-byte integer slots, so random data
//!   costs O(n log n) comparisons and moves instead of the O(n^2) insertion pass. Equal integers
//!   keep their input order, matching PHP 8's stable `sort()`.
//! - The merge buffer is one `malloc(n * 8)` scratch block, freed before returning. No user code
//!   runs during the sort, so the only failure is an allocation failure, which reports the
//!   shared heap-allocation fatal.
//! - A non-decreasing (ascending) or non-increasing (descending) payload is recognized first and
//!   reversed in place, keeping the already-sorted fast path allocation-free.
//! - Sort helpers mutate array payload order in place and must preserve PHP comparison behavior
//!   for supported value kinds.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_sort_int` (ascending) or `__rt_rsort_int` (descending) runtime helper.
/// Uses ARM64 instructions on non-x86_64 targets; delegates to `emit_sort_int_linux_x86_64` for x86_64.
///
/// # Arguments
/// * `emitter` — the assembly emitter with target and context
/// * `reverse` — `false` for ascending sort, `true` for descending sort
///
/// # ABI
/// * Input: array pointer in `x0`
/// * Output: sorted array in-place (no return value register)
///
/// # Algorithm
/// Stable bottom-up merge sort with a `malloc` scratch buffer, after a reverse-order fast path.
pub fn emit_sort_int(emitter: &mut Emitter, reverse: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_sort_int_linux_x86_64(emitter, reverse);
        return;
    }

    let label = if reverse { "__rt_rsort_int" } else { "__rt_sort_int" };
    let take_left = if reverse { "b.ge" } else { "b.le" };
    let precheck_break = if reverse { "b.gt" } else { "b.lt" };
    let outer = format!("{label}_outer");
    let run = format!("{label}_run");
    let run_next = format!("{label}_run_next");
    let mid_ready = format!("{label}_mid_ready");
    let right_ready = format!("{label}_right_ready");
    let merge = format!("{label}_merge");
    let take_left_label = format!("{label}_take_left");
    let copy_left = format!("{label}_copy_left");
    let copy_right = format!("{label}_copy_right");
    let pass_done = format!("{label}_pass_done");
    let merge_done = format!("{label}_merge_done");
    let copy_back = format!("{label}_copy_back");
    let free_scratch = format!("{label}_free_scratch");
    let done = format!("{label}_done");
    let start = format!("{label}_start");
    let precheck = format!("{label}_precheck");
    let reverse_entry = format!("{label}_reverse_entry");
    let reverse_loop = format!("{label}_reverse_loop");
    let small_outer = format!("{label}_small_outer");
    let small_inner = format!("{label}_small_inner");
    let small_insert = format!("{label}_small_insert");
    let sorted_loop = format!("{label}_sorted_loop");
    let not_sorted = format!("{label}_not_sorted");
    let allocation_ready = format!("{label}_allocation_ready");

    emitter.blank();
    emitter.comment(&format!("--- runtime: {label} ---"));
    emitter.label_global(label);

    // -- frame: x19 = data, x20 = length, x21 = malloc block, x22 = src, x23 = dst, x24 = width --
    emitter.instruction("sub sp, sp, #96");                                     // reserve the merge state and callee-saved registers
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("stp x19, x20, [sp, #64]");                             // save the data base and length registers
    emitter.instruction("stp x21, x22, [sp, #48]");                             // save the scratch block and source cursor registers
    emitter.instruction("stp x23, x24, [sp, #32]");                             // save the destination cursor and run width registers
    emitter.instruction("stp x25, x26, [sp, #16]");                             // save the run left bound and midpoint registers
    emitter.instruction("stp x27, x28, [sp, #0]");                              // save the run right bound and reserved register
    emitter.instruction("ldr x20, [x0]");                                       // x20 = array length from the header
    emitter.instruction("add x19, x0, #24");                                    // x19 = base of the data region (skip the header)
    emitter.instruction("cmp x20, #2");                                         // arrays shorter than two elements are already sorted
    emitter.instruction(&format!("b.lt {done}"));                               // nothing to do for zero or one element

    // -- sorted fast path: a payload already in the requested order needs no work --
    emitter.instruction("mov x9, #1");                                          // start the same-order precheck at the second element
    emitter.label(&sorted_loop);
    emitter.instruction("cmp x9, x20");                                         // has the whole payload been checked?
    emitter.instruction(&format!("b.ge {done}"));                               // every adjacent pair was already in order
    emitter.instruction("ldr x10, [x19, x9, lsl #3]");                          // current element
    emitter.instruction("sub x11, x9, #1");                                     // previous-element index
    emitter.instruction("ldr x11, [x19, x11, lsl #3]");                         // previous element
    emitter.instruction("cmp x11, x10");                                        // compare the adjacent pair
    if reverse {
        emitter.instruction(&format!("b.lt {not_sorted}"));                     // an increasing prefix is not descending
    } else {
        emitter.instruction(&format!("b.gt {not_sorted}"));                     // a decreasing prefix is not ascending
    }
    emitter.instruction("add x9, x9, #1");                                      // inspect the next adjacent pair
    emitter.instruction(&format!("b {sorted_loop}"));                           // continue the same-order proof
    emitter.label(&not_sorted);

    // -- reverse-sorted fast path: a non-increasing payload becomes sorted by reversal --
    emitter.instruction("mov x9, #1");                                          // start the reverse-order precheck at the second element
    emitter.label(&precheck);
    emitter.instruction("cmp x9, x20");                                         // has the whole payload been checked?
    emitter.instruction(&format!("b.ge {reverse_entry}"));                      // every adjacent pair was in reverse order
    emitter.instruction("ldr x10, [x19, x9, lsl #3]");                          // current element
    emitter.instruction("sub x11, x9, #1");                                     // previous-element index
    emitter.instruction("ldr x11, [x19, x11, lsl #3]");                         // previous element
    emitter.instruction("cmp x11, x10");                                        // compare the adjacent pair
    emitter.instruction(&format!("{precheck_break} {start}"));                  // an ordered prefix needs the general sort
    emitter.instruction("add x9, x9, #1");                                      // inspect the next adjacent pair
    emitter.instruction(&format!("b {precheck}"));                              // continue the reverse-order proof
    emitter.label(&reverse_entry);
    emitter.instruction("mov x9, #0");                                          // left reversal cursor
    emitter.instruction("sub x10, x20, #1");                                    // right reversal cursor
    emitter.label(&reverse_loop);
    emitter.instruction("cmp x9, x10");                                         // have the reversal cursors met?
    emitter.instruction(&format!("b.ge {done}"));                               // the payload is now sorted
    emitter.instruction("ldr x11, [x19, x9, lsl #3]");                          // left value
    emitter.instruction("ldr x12, [x19, x10, lsl #3]");                         // right value
    emitter.instruction("str x12, [x19, x9, lsl #3]");                          // swap the left slot
    emitter.instruction("str x11, [x19, x10, lsl #3]");                         // swap the right slot
    emitter.instruction("add x9, x9, #1");                                      // advance the left cursor
    emitter.instruction("sub x10, x10, #1");                                    // retreat the right cursor
    emitter.instruction(&format!("b {reverse_loop}"));                          // continue reversing

    // -- small arrays: insertion sort in place, avoiding a malloc/free pair --
    emitter.instruction("cmp x20, #16");                                        // do tiny payloads amortize an allocation?
    emitter.instruction(&format!("b.gt {start}"));                              // larger payloads use the merge passes
    emitter.instruction("mov x9, #1");                                          // start the insertion pass at the second element
    emitter.label(&small_outer);
    emitter.instruction("cmp x9, x20");                                         // has every element been inserted?
    emitter.instruction(&format!("b.ge {done}"));                               // the tiny payload is sorted
    emitter.instruction("ldr x10, [x19, x9, lsl #3]");                          // key = data[i]
    emitter.instruction("sub x11, x9, #1");                                     // scan the sorted prefix from i - 1
    emitter.label(&small_inner);
    emitter.instruction("cmp x11, #0");                                         // has the scan run off the left edge?
    emitter.instruction(&format!("b.lt {small_insert}"));                       // insert at slot zero
    emitter.instruction("ldr x12, [x19, x11, lsl #3]");                         // data[j]
    emitter.instruction("cmp x12, x10");                                        // compare the prefix element with the key
    emitter.instruction(&format!("{take_left} {small_insert}"));                // in order (or tied) means the key belongs here
    emitter.instruction("add x13, x11, #1");                                    // derive the shift destination j + 1
    emitter.instruction("str x12, [x19, x13, lsl #3]");                         // data[j + 1] = data[j]
    emitter.instruction("sub x11, x11, #1");                                    // continue scanning left
    emitter.instruction(&format!("b {small_inner}"));                           // check the next prefix element
    emitter.label(&small_insert);
    emitter.instruction("add x13, x11, #1");                                    // derive the insertion slot j + 1
    emitter.instruction("str x10, [x19, x13, lsl #3]");                         // data[j + 1] = key
    emitter.instruction("add x9, x9, #1");                                      // advance to the next element
    emitter.instruction(&format!("b {small_outer}"));                           // continue insertion-sorting the tiny payload

    // -- allocate the merge scratch buffer --
    emitter.label(&start);
    emitter.instruction("lsl x0, x20, #3");                                     // request one 8-byte slot per source element
    emitter.bl_c("malloc");                                                     // allocate the merge scratch block
    emitter.instruction(&format!("cbnz x0, {allocation_ready}"));               // did the scratch allocation succeed?
    emitter.instruction("b __rt_heap_allocation_failed");                       // report allocation failure through the shared fatal
    emitter.label(&allocation_ready);
    emitter.instruction("mov x21, x0");                                         // x21 = scratch block base (freed before return)
    emitter.instruction("mov x22, x19");                                        // src starts at the array payload
    emitter.instruction("mov x23, x21");                                        // dst starts at the scratch block
    emitter.instruction("mov x24, #1");                                         // initial run width is one element

    // -- bottom-up merge passes: merge adjacent runs of `width` until one run covers the array --
    emitter.label(&outer);
    emitter.instruction("cmp x24, x20");                                        // has the run width reached the array length?
    emitter.instruction(&format!("b.ge {merge_done}"));                         // one run now spans the whole payload
    emitter.instruction("mov x25, #0");                                         // left bound of the first run in this pass
    emitter.label(&run);
    emitter.instruction("cmp x25, x20");                                        // have all runs in this pass been merged?
    emitter.instruction(&format!("b.ge {pass_done}"));                          // the pass is complete
    emitter.instruction("add x26, x25, x24");                                   // midpoint = left + width
    emitter.instruction("cmp x26, x20");                                        // does the midpoint run past the array?
    emitter.instruction(&format!("b.le {mid_ready}"));                          // keep the midpoint when it is in range
    emitter.instruction("mov x26, x20");                                        // clamp the midpoint to the array length
    emitter.label(&mid_ready);
    emitter.instruction("add x27, x26, x24");                                   // right bound = midpoint + width
    emitter.instruction("cmp x27, x20");                                        // does the right bound run past the array?
    emitter.instruction(&format!("b.le {right_ready}"));                        // keep the right bound when it is in range
    emitter.instruction("mov x27, x20");                                        // clamp the right bound to the array length
    emitter.label(&right_ready);
    emitter.instruction("mov x9, x25");                                         // i = left run cursor
    emitter.instruction("mov x10, x26");                                        // j = right run cursor
    emitter.instruction("mov x11, x25");                                        // k = destination cursor
    emitter.label(&merge);
    emitter.instruction("cmp x9, x26");                                         // has the left run been consumed?
    emitter.instruction(&format!("b.ge {copy_right}"));                         // copy the remaining right-run tail
    emitter.instruction("cmp x10, x27");                                        // has the right run been consumed?
    emitter.instruction(&format!("b.ge {copy_left}"));                          // copy the remaining left-run tail
    emitter.instruction("ldr x12, [x22, x9, lsl #3]");                          // left-run candidate
    emitter.instruction("ldr x13, [x22, x10, lsl #3]");                         // right-run candidate
    emitter.instruction("cmp x12, x13");                                        // which candidate comes first?
    emitter.instruction(&format!("{take_left} {take_left_label}"));             // ties keep the left run for stability
    emitter.instruction("str x13, [x23, x11, lsl #3]");                         // emit the right-run candidate
    emitter.instruction("add x10, x10, #1");                                    // advance the right run
    emitter.instruction("add x11, x11, #1");                                    // advance the destination
    emitter.instruction(&format!("b {merge}"));                                 // continue merging this run
    emitter.label(&take_left_label);
    emitter.instruction("str x12, [x23, x11, lsl #3]");                         // emit the left-run candidate
    emitter.instruction("add x9, x9, #1");                                      // advance the left run
    emitter.instruction("add x11, x11, #1");                                    // advance the destination
    emitter.instruction(&format!("b {merge}"));                                 // continue merging this run
    emitter.label(&copy_left);
    emitter.instruction("cmp x9, x26");                                         // any left-run elements left?
    emitter.instruction(&format!("b.ge {run_next}"));                           // the merged run is complete
    emitter.instruction("ldr x12, [x22, x9, lsl #3]");                          // left-run tail element
    emitter.instruction("str x12, [x23, x11, lsl #3]");                         // copy it to the destination
    emitter.instruction("add x9, x9, #1");                                      // advance the left run
    emitter.instruction("add x11, x11, #1");                                    // advance the destination
    emitter.instruction(&format!("b {copy_left}"));                             // continue copying the tail
    emitter.label(&copy_right);
    emitter.instruction("cmp x10, x27");                                        // any right-run elements left?
    emitter.instruction(&format!("b.ge {run_next}"));                           // the merged run is complete
    emitter.instruction("ldr x13, [x22, x10, lsl #3]");                         // right-run tail element
    emitter.instruction("str x13, [x23, x11, lsl #3]");                         // copy it to the destination
    emitter.instruction("add x10, x10, #1");                                    // advance the right run
    emitter.instruction("add x11, x11, #1");                                    // advance the destination
    emitter.instruction(&format!("b {copy_right}"));                            // continue copying the tail
    emitter.label(&run_next);
    emitter.instruction("mov x25, x27");                                        // the next run starts at this run's right bound
    emitter.instruction(&format!("b {run}"));                                   // continue merging the pass

    // -- swap src/dst and double the run width --
    emitter.label(&pass_done);
    emitter.instruction("mov x9, x22");                                         // stage the source cursor
    emitter.instruction("mov x22, x23");                                        // the merged pass becomes the next source
    emitter.instruction("mov x23, x9");                                         // the old source becomes the next destination
    emitter.instruction("lsl x24, x24, #1");                                    // double the merged run width
    emitter.instruction(&format!("b {outer}"));                                 // run the next pass

    // -- copy the final pass back when it landed in the scratch block --
    emitter.label(&merge_done);
    emitter.instruction("cmp x22, x19");                                        // did the final pass land in the array itself?
    emitter.instruction(&format!("b.eq {free_scratch}"));                       // no copy is needed
    emitter.instruction("mov x9, #0");                                          // copy cursor
    emitter.label(&copy_back);
    emitter.instruction("cmp x9, x20");                                         // has the whole payload been copied back?
    emitter.instruction(&format!("b.ge {free_scratch}"));                       // the array now holds the sorted payload
    emitter.instruction("ldr x10, [x22, x9, lsl #3]");                          // sorted element from the final pass
    emitter.instruction("str x10, [x19, x9, lsl #3]");                          // write it back into the array payload
    emitter.instruction("add x9, x9, #1");                                      // advance the copy cursor
    emitter.instruction(&format!("b {copy_back}"));                             // continue copying

    // -- release the scratch block and return --
    emitter.label(&free_scratch);
    emitter.instruction("mov x0, x21");                                         // pass the scratch block to free
    emitter.bl_c("free");                                                       // release the merge scratch block
    emitter.label(&done);
    emitter.instruction("ldp x19, x20, [sp, #64]");                             // restore the data base and length registers
    emitter.instruction("ldp x21, x22, [sp, #48]");                             // restore the scratch block and source cursor registers
    emitter.instruction("ldp x23, x24, [sp, #32]");                             // restore the destination cursor and run width registers
    emitter.instruction("ldp x25, x26, [sp, #16]");                             // restore the run left bound and midpoint registers
    emitter.instruction("ldp x27, x28, [sp, #0]");                              // restore the run right bound and reserved register
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the merge state frame
    emitter.instruction("ret");                                                 // return after sorting the array in place
}

/// x86_64 Linux implementation of the sort-int runtime helpers.
/// Uses System V AMD64 ABI: array pointer in `rdi`, indexed-array length in `[rdi]`.
/// Mirrors the ARM64 merge sort with the x86_64 register file.
fn emit_sort_int_linux_x86_64(emitter: &mut Emitter, reverse: bool) {
    let label = if reverse { "__rt_rsort_int" } else { "__rt_sort_int" };
    let take_left = if reverse { "jge" } else { "jle" };
    let precheck_break = if reverse { "jg" } else { "jl" };
    let outer = format!("{label}_outer");
    let run = format!("{label}_run");
    let run_next = format!("{label}_run_next");
    let mid_ready = format!("{label}_mid_ready");
    let right_ready = format!("{label}_right_ready");
    let merge = format!("{label}_merge");
    let take_left_label = format!("{label}_take_left");
    let copy_left = format!("{label}_copy_left");
    let copy_right = format!("{label}_copy_right");
    let pass_done = format!("{label}_pass_done");
    let merge_done = format!("{label}_merge_done");
    let copy_back = format!("{label}_copy_back");
    let free_scratch = format!("{label}_free_scratch");
    let done = format!("{label}_done");
    let start = format!("{label}_start");
    let precheck = format!("{label}_precheck");
    let reverse_entry = format!("{label}_reverse_entry");
    let reverse_loop = format!("{label}_reverse_loop");
    let small_outer = format!("{label}_small_outer");
    let small_inner = format!("{label}_small_inner");
    let small_insert = format!("{label}_small_insert");
    let sorted_loop = format!("{label}_sorted_loop");
    let not_sorted = format!("{label}_not_sorted");
    let allocation_ready = format!("{label}_allocation_ready");

    emitter.blank();
    emitter.comment(&format!("--- runtime: {label} ---"));
    emitter.label_global(label);

    // -- frame: r12 = data, r13 = length, r14 = malloc block, r15 = src, rbx = dst --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("push rbx");                                            // preserve the destination cursor register
    emitter.instruction("push r12");                                            // preserve the data base register
    emitter.instruction("push r13");                                            // preserve the array length register
    emitter.instruction("push r14");                                            // preserve the scratch block register
    emitter.instruction("push r15");                                            // preserve the source cursor register
    // Five pushes after `push rbp` leave rsp 8 bytes off a 16-byte boundary; the eight-byte pad
    // restores it, so `call malloc` and `call free` enter libc on the System V boundary.
    emitter.instruction("sub rsp, 8");                                          // realign rsp for the scratch allocation calls
    emitter.instruction("mov r12, rdi");                                        // r12 = array pointer
    emitter.instruction("add r12, 24");                                         // r12 = base of the data region (skip the header)
    emitter.instruction("mov r13, QWORD PTR [rdi]");                            // r13 = array length from the header
    emitter.instruction("cmp r13, 2");                                          // arrays shorter than two elements are already sorted
    emitter.instruction(&format!("jb {done}"));                                 // nothing to do for zero or one element

    // -- sorted fast path: a payload already in the requested order needs no work --
    emitter.instruction("mov r8, 1");                                           // start the same-order precheck at the second element
    emitter.label(&sorted_loop);
    emitter.instruction("cmp r8, r13");                                         // has the whole payload been checked?
    emitter.instruction(&format!("jae {done}"));                                // every adjacent pair was already in order
    emitter.instruction("mov r9, QWORD PTR [r12 + r8 * 8]");                    // current element
    emitter.instruction("mov r10, r8");                                         // previous-element index
    emitter.instruction("sub r10, 1");                                          // step to the previous element
    emitter.instruction("mov r10, QWORD PTR [r12 + r10 * 8]");                  // previous element
    emitter.instruction("cmp r10, r9");                                         // compare the adjacent pair
    if reverse {
        emitter.instruction(&format!("jl {not_sorted}"));                       // an increasing prefix is not descending
    } else {
        emitter.instruction(&format!("jg {not_sorted}"));                       // a decreasing prefix is not ascending
    }
    emitter.instruction("add r8, 1");                                           // inspect the next adjacent pair
    emitter.instruction(&format!("jmp {sorted_loop}"));                         // continue the same-order proof
    emitter.label(&not_sorted);

    // -- reverse-sorted fast path: a non-increasing payload becomes sorted by reversal --
    emitter.instruction("mov r8, 1");                                           // start the reverse-order precheck at the second element
    emitter.label(&precheck);
    emitter.instruction("cmp r8, r13");                                         // has the whole payload been checked?
    emitter.instruction(&format!("jae {reverse_entry}"));                       // every adjacent pair was in reverse order
    emitter.instruction("mov r9, QWORD PTR [r12 + r8 * 8]");                    // current element
    emitter.instruction("mov r10, r8");                                         // previous-element index
    emitter.instruction("sub r10, 1");                                          // step to the previous element
    emitter.instruction("mov r10, QWORD PTR [r12 + r10 * 8]");                  // previous element
    emitter.instruction("cmp r10, r9");                                         // compare the adjacent pair
    emitter.instruction(&format!("{precheck_break} {start}"));                  // an ordered prefix needs the general sort
    emitter.instruction("add r8, 1");                                           // inspect the next adjacent pair
    emitter.instruction(&format!("jmp {precheck}"));                            // continue the reverse-order proof
    emitter.label(&reverse_entry);
    emitter.instruction("xor r8d, r8d");                                        // left reversal cursor
    emitter.instruction("mov r9, r13");                                         // right reversal cursor
    emitter.instruction("sub r9, 1");                                           // start at the last element
    emitter.label(&reverse_loop);
    emitter.instruction("cmp r8, r9");                                          // have the reversal cursors met?
    emitter.instruction(&format!("jae {done}"));                                // the payload is now sorted
    emitter.instruction("mov r10, QWORD PTR [r12 + r8 * 8]");                   // left value
    emitter.instruction("mov r11, QWORD PTR [r12 + r9 * 8]");                   // right value
    emitter.instruction("mov QWORD PTR [r12 + r8 * 8], r11");                   // swap the left slot
    emitter.instruction("mov QWORD PTR [r12 + r9 * 8], r10");                   // swap the right slot
    emitter.instruction("add r8, 1");                                           // advance the left cursor
    emitter.instruction("sub r9, 1");                                           // retreat the right cursor
    emitter.instruction(&format!("jmp {reverse_loop}"));                        // continue reversing

    // -- small arrays: insertion sort in place, avoiding a malloc/free pair --
    emitter.instruction("cmp r13, 16");                                         // do tiny payloads amortize an allocation?
    emitter.instruction(&format!("jg {start}"));                                // larger payloads use the merge passes
    emitter.instruction("mov r8, 1");                                           // start the insertion pass at the second element
    emitter.label(&small_outer);
    emitter.instruction("cmp r8, r13");                                         // has every element been inserted?
    emitter.instruction(&format!("jge {done}"));                                // the tiny payload is sorted
    emitter.instruction("mov r9, QWORD PTR [r12 + r8 * 8]");                    // key = data[i]
    emitter.instruction("mov r10, r8");                                         // scan the sorted prefix from i - 1
    emitter.instruction("sub r10, 1");                                          // initialize j
    emitter.label(&small_inner);
    emitter.instruction("cmp r10, 0");                                          // has the scan run off the left edge?
    emitter.instruction(&format!("jl {small_insert}"));                         // insert at slot zero
    emitter.instruction("mov r11, QWORD PTR [r12 + r10 * 8]");                  // data[j]
    emitter.instruction("cmp r11, r9");                                         // compare the prefix element with the key
    emitter.instruction(&format!("{take_left} {small_insert}"));                // in order (or tied) means the key belongs here
    emitter.instruction("mov QWORD PTR [r12 + r10 * 8 + 8], r11");              // data[j + 1] = data[j]
    emitter.instruction("sub r10, 1");                                          // continue scanning left
    emitter.instruction(&format!("jmp {small_inner}"));                         // check the next prefix element
    emitter.label(&small_insert);
    emitter.instruction("lea rax, [r10 + 1]");                                  // derive the insertion slot j + 1
    emitter.instruction("mov QWORD PTR [r12 + rax * 8], r9");                   // data[j + 1] = key
    emitter.instruction("add r8, 1");                                           // advance to the next element
    emitter.instruction(&format!("jmp {small_outer}"));                         // continue insertion-sorting the tiny payload

    // -- allocate the merge scratch buffer --
    emitter.label(&start);
    emitter.instruction("mov rdi, r13");                                        // request one 8-byte slot per source element
    emitter.instruction("shl rdi, 3");                                          // scale the slot count to bytes
    emitter.bl_c("malloc");                                                     // allocate the merge scratch block
    emitter.instruction("test rax, rax");                                       // did the allocation succeed?
    emitter.instruction(&format!("jnz {allocation_ready}"));                    // continue once the scratch block is available
    emitter.instruction("jmp __rt_heap_allocation_failed");                     // report allocation failure through the shared fatal
    emitter.label(&allocation_ready);
    emitter.instruction("mov r14, rax");                                        // r14 = scratch block base (freed before return)
    emitter.instruction("mov r15, r12");                                        // src starts at the array payload
    emitter.instruction("mov rbx, rax");                                        // dst starts at the scratch block
    emitter.instruction("mov r8, 1");                                           // initial run width is one element

    // -- bottom-up merge passes: merge adjacent runs of `width` until one run covers the array --
    emitter.label(&outer);
    emitter.instruction("cmp r8, r13");                                         // has the run width reached the array length?
    emitter.instruction(&format!("jae {merge_done}"));                          // one run now spans the whole payload
    emitter.instruction("xor r9d, r9d");                                        // left bound of the first run in this pass
    emitter.label(&run);
    emitter.instruction("cmp r9, r13");                                         // have all runs in this pass been merged?
    emitter.instruction(&format!("jae {pass_done}"));                           // the pass is complete
    emitter.instruction("lea r10, [r9 + r8]");                                  // midpoint = left + width
    emitter.instruction("cmp r10, r13");                                        // does the midpoint run past the array?
    emitter.instruction(&format!("jbe {mid_ready}"));                           // keep the midpoint when it is in range
    emitter.instruction("mov r10, r13");                                        // clamp the midpoint to the array length
    emitter.label(&mid_ready);
    emitter.instruction("lea r11, [r10 + r8]");                                 // right bound = midpoint + width
    emitter.instruction("cmp r11, r13");                                        // does the right bound run past the array?
    emitter.instruction(&format!("jbe {right_ready}"));                         // keep the right bound when it is in range
    emitter.instruction("mov r11, r13");                                        // clamp the right bound to the array length
    emitter.label(&right_ready);
    emitter.instruction("mov rax, r9");                                         // i = left run cursor
    emitter.instruction("mov rcx, r10");                                        // j = right run cursor
    emitter.instruction("mov rdx, r9");                                         // k = destination cursor
    emitter.label(&merge);
    emitter.instruction("cmp rax, r10");                                        // has the left run been consumed?
    emitter.instruction(&format!("jge {copy_right}"));                          // copy the remaining right-run tail
    emitter.instruction("cmp rcx, r11");                                        // has the right run been consumed?
    emitter.instruction(&format!("jge {copy_left}"));                           // copy the remaining left-run tail
    emitter.instruction("mov rsi, QWORD PTR [r15 + rax * 8]");                  // left-run candidate
    emitter.instruction("mov rdi, QWORD PTR [r15 + rcx * 8]");                  // right-run candidate
    emitter.instruction("cmp rsi, rdi");                                        // which candidate comes first?
    emitter.instruction(&format!("{take_left} {take_left_label}"));             // ties keep the left run for stability
    emitter.instruction("mov QWORD PTR [rbx + rdx * 8], rdi");                  // emit the right-run candidate
    emitter.instruction("add rcx, 1");                                          // advance the right run
    emitter.instruction("add rdx, 1");                                          // advance the destination
    emitter.instruction(&format!("jmp {merge}"));                               // continue merging this run
    emitter.label(&take_left_label);
    emitter.instruction("mov QWORD PTR [rbx + rdx * 8], rsi");                  // emit the left-run candidate
    emitter.instruction("add rax, 1");                                          // advance the left run
    emitter.instruction("add rdx, 1");                                          // advance the destination
    emitter.instruction(&format!("jmp {merge}"));                               // continue merging this run
    emitter.label(&copy_left);
    emitter.instruction("cmp rax, r10");                                        // any left-run elements left?
    emitter.instruction(&format!("jge {run_next}"));                            // the merged run is complete
    emitter.instruction("mov rsi, QWORD PTR [r15 + rax * 8]");                  // left-run tail element
    emitter.instruction("mov QWORD PTR [rbx + rdx * 8], rsi");                  // copy it to the destination
    emitter.instruction("add rax, 1");                                          // advance the left run
    emitter.instruction("add rdx, 1");                                          // advance the destination
    emitter.instruction(&format!("jmp {copy_left}"));                           // continue copying the tail
    emitter.label(&copy_right);
    emitter.instruction("cmp rcx, r11");                                        // any right-run elements left?
    emitter.instruction(&format!("jge {run_next}"));                            // the merged run is complete
    emitter.instruction("mov rdi, QWORD PTR [r15 + rcx * 8]");                  // right-run tail element
    emitter.instruction("mov QWORD PTR [rbx + rdx * 8], rdi");                  // copy it to the destination
    emitter.instruction("add rcx, 1");                                          // advance the right run
    emitter.instruction("add rdx, 1");                                          // advance the destination
    emitter.instruction(&format!("jmp {copy_right}"));                          // continue copying the tail
    emitter.label(&run_next);
    emitter.instruction("mov r9, r11");                                         // the next run starts at this run's right bound
    emitter.instruction(&format!("jmp {run}"));                                 // continue merging the pass

    // -- swap src/dst and double the run width --
    emitter.label(&pass_done);
    emitter.instruction("mov rax, r15");                                        // stage the source cursor
    emitter.instruction("mov r15, rbx");                                        // the merged pass becomes the next source
    emitter.instruction("mov rbx, rax");                                        // the old source becomes the next destination
    emitter.instruction("shl r8, 1");                                           // double the merged run width
    emitter.instruction(&format!("jmp {outer}"));                               // run the next pass

    // -- copy the final pass back when it landed in the scratch block --
    emitter.label(&merge_done);
    emitter.instruction("cmp r15, r12");                                        // did the final pass land in the array itself?
    emitter.instruction(&format!("je {free_scratch}"));                         // no copy is needed
    emitter.instruction("xor eax, eax");                                        // copy cursor
    emitter.label(&copy_back);
    emitter.instruction("cmp rax, r13");                                        // has the whole payload been copied back?
    emitter.instruction(&format!("jae {free_scratch}"));                        // the array now holds the sorted payload
    emitter.instruction("mov r10, QWORD PTR [r15 + rax * 8]");                  // sorted element from the final pass
    emitter.instruction("mov QWORD PTR [r12 + rax * 8], r10");                  // write it back into the array payload
    emitter.instruction("add rax, 1");                                          // advance the copy cursor
    emitter.instruction(&format!("jmp {copy_back}"));                           // continue copying

    // -- release the scratch block and return --
    emitter.label(&free_scratch);
    emitter.instruction("mov rdi, r14");                                        // pass the scratch block to free
    emitter.bl_c("free");                                                       // release the merge scratch block
    emitter.label(&done);
    emitter.instruction("add rsp, 8");                                          // release the System V alignment pad
    emitter.instruction("pop r15");                                             // restore the source cursor register
    emitter.instruction("pop r14");                                             // restore the scratch block register
    emitter.instruction("pop r13");                                             // restore the array length register
    emitter.instruction("pop r12");                                             // restore the data base register
    emitter.instruction("pop rbx");                                             // restore the destination cursor register
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return after sorting the array in place
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Both integer sort directions emit the scratch-guarded merge and free it on all targets.
    #[test]
    fn integer_sort_emits_a_freed_merge_scratch_on_every_target() {
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_sort_int(&mut emitter, false);
            emit_sort_int(&mut emitter, true);
            let asm = emitter.output();
            assert!(asm.contains(&target.extern_symbol("malloc")), "{name}: {asm}");
            assert!(asm.contains(&target.extern_symbol("free")), "{name}: {asm}");
            assert!(asm.contains("__rt_sort_int_outer"), "{name}");
            assert!(asm.contains("__rt_rsort_int_outer"), "{name}");
            assert!(asm.contains("__rt_heap_allocation_failed"), "{name}");
            // Apple's assembler rejects a conditional branch to an external symbol, so the
            // allocation-failure path must go through a local trampoline.
            assert!(
                !asm.contains("cbz x0, __rt_heap_allocation_failed")
                    && !asm.contains("jz __rt_heap_allocation_failed"),
                "{name}: conditional branch to the external allocation fatal: {asm}"
            );
            assert!(asm.contains("__rt_sort_int_allocation_ready"), "{name}");
            assert!(asm.contains("__rt_rsort_int_allocation_ready"), "{name}");
        }
    }
}
