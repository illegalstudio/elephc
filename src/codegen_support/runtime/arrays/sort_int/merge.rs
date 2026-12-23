//! Purpose:
//! Emits the inline bottom-up merge passes of `__rt_sort_int` / `__rt_rsort_int`, for payloads
//! whose initial runs of `RUN_LENGTH` elements are already insertion sorted.
//!
//! Called from:
//! - `super::emit_sort_int` on each supported instruction set.
//!
//! Key details:
//! - Comparisons are direct signed 64-bit `cmp`s and every cursor lives in a register, so no
//!   comparison thunk is called and nothing is reloaded from the stack inside a merge.
//! - The next element is selected without a data-dependent branch, which random payloads would
//!   mispredict half of the time.
//! - One `malloc`ed scratch block of the payload size is used and freed before returning; the
//!   passes alternate between it and the array, with a final copy back when needed. A failed
//!   allocation exits through `__rt_heap_allocation_failed`, like `__rt_merge_sort`.
//! - Ties take the left run.

use super::RUN_LENGTH;
use crate::codegen_support::emit::Emitter;

/// Emits the AArch64 merge passes. Input: `x0` = first payload slot, `x1` = element count,
/// which exceeds `RUN_LENGTH`. Returns to the sort's caller.
pub(super) fn emit_merge_aarch64(emitter: &mut Emitter, label: &str, reverse: bool) {
    let (right_first, in_order) = if reverse { ("gt", "b.ge") } else { ("lt", "b.le") };
    let allocated = format!("{label}_allocated");
    let pass = format!("{label}_pass");
    let run = format!("{label}_run");
    let merge_loop = format!("{label}_merge_loop");
    let drain_left = format!("{label}_drain_left");
    let drain_right = format!("{label}_drain_right");
    let run_next = format!("{label}_run_next");
    let pass_done = format!("{label}_pass_done");
    let passes_done = format!("{label}_passes_done");
    let copy_back = format!("{label}_copy_back");
    let release = format!("{label}_release");
    let width = RUN_LENGTH * 8;

    // -- keep the array, its byte size and the scratch block across the two C calls --
    emitter.instruction("stp x29, x30, [sp, #-48]!");                           // preserve the caller frame and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame
    emitter.instruction("str x0, [sp, #16]");                                   // save the first payload slot
    emitter.instruction("lsl x1, x1, #3");                                      // x1 = payload size in bytes
    emitter.instruction("str x1, [sp, #24]");                                   // save the payload size
    emitter.instruction("mov x0, x1");                                          // request one scratch block of the payload size
    emitter.bl_c("malloc");                                                     // allocate the merge scratch block
    emitter.instruction(&format!("cbnz x0, {allocated}"));                      // continue once the scratch block is available
    emitter.instruction("b __rt_heap_allocation_failed");                       // fail like any other heap allocation
    emitter.label(&allocated);
    emitter.instruction("str x0, [sp, #32]");                                   // save the scratch block for the final free
    emitter.instruction("ldr x9, [sp, #16]");                                   // x9 = source buffer, the array first
    emitter.instruction("mov x10, x0");                                         // x10 = destination buffer
    emitter.instruction("ldr x11, [sp, #24]");                                  // x11 = payload size in bytes
    emitter.instruction(&format!("mov x12, #{width}"));                         // x12 = run width in bytes

    // -- one pass merges every pair of adjacent runs from the source into the destination --
    emitter.label(&pass);
    emitter.instruction("cmp x12, x11");                                        // does one run span the whole payload?
    emitter.instruction(&format!("b.ge {passes_done}"));                        // the source buffer is sorted
    emitter.instruction("mov x13, #0");                                         // x13 = byte offset of the next pair of runs
    emitter.label(&run);
    emitter.instruction("cmp x13, x11");                                        // has every pair been merged?
    emitter.instruction(&format!("b.ge {pass_done}"));                          // the pass is complete
    emitter.instruction("add x15, x13, x12");                                   // middle offset of this pair
    emitter.instruction("cmp x15, x11");                                        // does the left run reach past the payload?
    emitter.instruction("csel x15, x15, x11, lt");                              // clip the middle offset
    emitter.instruction("add x2, x15, x12");                                    // end offset of this pair
    emitter.instruction("cmp x2, x11");                                         // does the right run reach past the payload?
    emitter.instruction("csel x2, x2, x11, lt");                                // clip the end offset
    emitter.instruction("add x14, x9, x13");                                    // x14 = left cursor
    emitter.instruction("add x15, x9, x15");                                    // x15 = end of the left run
    emitter.instruction("mov x1, x15");                                         // x1 = right cursor
    emitter.instruction("add x2, x9, x2");                                      // x2 = end of the right run
    emitter.instruction("add x3, x10, x13");                                    // x3 = destination cursor
    emitter.instruction("cmp x1, x2");                                          // is there a right run at all?
    emitter.instruction(&format!("b.ge {drain_left}"));                         // a lone run is only copied
    emitter.instruction("ldur x4, [x1, #-8]");                                  // last element of the left run
    emitter.instruction("ldr x5, [x1]");                                        // first element of the right run
    emitter.instruction("cmp x4, x5");                                          // do the runs already follow each other in order?
    emitter.instruction(&format!("{in_order} {drain_left}"));                   // copy both without merging

    // -- take the next element from either run without a data-dependent branch --
    emitter.label(&merge_loop);
    emitter.instruction("cmp x14, x15");                                        // is the left run exhausted?
    emitter.instruction("ccmp x1, x2, #2, lo");                                 // if not, is the right run exhausted?
    emitter.instruction(&format!("b.hs {drain_left}"));                         // one run is exhausted
    emitter.instruction("ldr x4, [x14]");                                       // x4 = left head
    emitter.instruction("ldr x5, [x1]");                                        // x5 = right head
    emitter.instruction("cmp x5, x4");                                          // must the right head go first?
    emitter.instruction(&format!("cset x6, {right_first}"));                    // x6 = 1 when the right head is taken
    emitter.instruction(&format!("csel x7, x5, x4, {right_first}"));            // x7 = the element taken
    emitter.instruction("str x7, [x3], #8");                                    // append it to the destination
    emitter.instruction("add x1, x1, x6, lsl #3");                              // advance the right cursor when it was taken
    emitter.instruction("eor x6, x6, #1");                                      // invert the selection
    emitter.instruction("add x14, x14, x6, lsl #3");                            // advance the left cursor otherwise
    emitter.instruction(&format!("b {merge_loop}"));                            // select the next element

    // -- copy whatever remains of the run that was not exhausted --
    emitter.label(&drain_left);
    emitter.instruction("cmp x14, x15");                                        // any left-run element remaining?
    emitter.instruction(&format!("b.hs {drain_right}"));                        // continue with the right run
    emitter.instruction("ldr x4, [x14], #8");                                   // read the next left element
    emitter.instruction("str x4, [x3], #8");                                    // append it to the destination
    emitter.instruction(&format!("b {drain_left}"));                            // keep draining the left run
    emitter.label(&drain_right);
    emitter.instruction("cmp x1, x2");                                          // any right-run element remaining?
    emitter.instruction(&format!("b.hs {run_next}"));                           // this pair is merged
    emitter.instruction("ldr x4, [x1], #8");                                    // read the next right element
    emitter.instruction("str x4, [x3], #8");                                    // append it to the destination
    emitter.instruction(&format!("b {drain_right}"));                           // keep draining the right run
    emitter.label(&run_next);
    emitter.instruction("sub x13, x2, x9");                                     // the next pair starts where this one ended
    emitter.instruction(&format!("b {run}"));                                   // merge the next pair

    // -- the destination becomes the next source, and runs are twice as wide --
    emitter.label(&pass_done);
    emitter.instruction("mov x4, x9");                                          // hold the old source buffer
    emitter.instruction("mov x9, x10");                                         // the merged buffer is the next source
    emitter.instruction("mov x10, x4");                                         // the old source is the next destination
    emitter.instruction("lsl x12, x12, #1");                                    // double the run width
    emitter.instruction(&format!("b {pass}"));                                  // start the next pass

    // -- bring the result back into the array when the last pass left it in the scratch block --
    emitter.label(&passes_done);
    emitter.instruction("ldr x3, [sp, #16]");                                   // x3 = the array payload
    emitter.instruction("cmp x9, x3");                                          // is the result already in the array?
    emitter.instruction(&format!("b.eq {release}"));                            // nothing to copy
    emitter.instruction("add x15, x9, x11");                                    // end of the sorted scratch block
    emitter.label(&copy_back);
    emitter.instruction("cmp x9, x15");                                         // has every element been copied?
    emitter.instruction(&format!("b.hs {release}"));                            // the array holds the sorted payload
    emitter.instruction("ldr x4, [x9], #8");                                    // read the next sorted element
    emitter.instruction("str x4, [x3], #8");                                    // store it into the array
    emitter.instruction(&format!("b {copy_back}"));                             // continue copying
    emitter.label(&release);
    emitter.instruction("ldr x0, [sp, #32]");                                   // recover the scratch block
    emitter.bl_c("free");                                                       // release the merge scratch block
    emitter.instruction("ldp x29, x30, [sp], #48");                             // restore the caller frame and return address
    emitter.instruction("ret");                                                 // the payload is sorted
}

/// Emits the x86_64 merge passes. Input: `rdi` = first payload slot, `rsi` = element count,
/// which exceeds `RUN_LENGTH`. Returns to the sort's caller.
pub(super) fn emit_merge_x86_64(emitter: &mut Emitter, label: &str, reverse: bool) {
    let (right_first, take_right, in_order) =
        if reverse { ("setg", "cmovg", "jge") } else { ("setl", "cmovl", "jle") };
    let allocated = format!("{label}_allocated");
    let pass = format!("{label}_pass");
    let run = format!("{label}_run");
    let merge_loop = format!("{label}_merge_loop");
    let drain_left = format!("{label}_drain_left");
    let drain_right = format!("{label}_drain_right");
    let run_next = format!("{label}_run_next");
    let pass_done = format!("{label}_pass_done");
    let passes_done = format!("{label}_passes_done");
    let copy_back = format!("{label}_copy_back");
    let release = format!("{label}_release");
    let width = RUN_LENGTH * 8;

    // -- keep the array, sizes and buffers in callee-saved registers across the two C calls --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame
    emitter.instruction("push rbx");                                            // preserve rbx, the array payload
    emitter.instruction("push r12");                                            // preserve r12, the payload size
    emitter.instruction("push r13");                                            // preserve r13, the run width
    emitter.instruction("push r14");                                            // preserve r14, the source buffer
    emitter.instruction("push r15");                                            // preserve r15, the destination buffer
    emitter.instruction("sub rsp, 8");                                          // keep the scratch block and align the stack
    emitter.instruction("mov rbx, rdi");                                        // rbx = first payload slot
    emitter.instruction("mov r12, rsi");                                        // r12 = element count
    emitter.instruction("shl r12, 3");                                          // r12 = payload size in bytes
    emitter.instruction("mov rdi, r12");                                        // request one scratch block of the payload size
    emitter.bl_c("malloc");                                                     // allocate the merge scratch block
    emitter.instruction("test rax, rax");                                       // did the allocation succeed?
    emitter.instruction(&format!("jnz {allocated}"));                           // continue once the scratch block is available
    emitter.instruction("jmp __rt_heap_allocation_failed");                     // fail like any other heap allocation
    emitter.label(&allocated);
    emitter.instruction("mov QWORD PTR [rsp], rax");                            // save the scratch block for the final free
    emitter.instruction("mov r14, rbx");                                        // r14 = source buffer, the array first
    emitter.instruction("mov r15, rax");                                        // r15 = destination buffer
    emitter.instruction(&format!("mov r13, {width}"));                          // r13 = run width in bytes

    // -- one pass merges every pair of adjacent runs from the source into the destination --
    emitter.label(&pass);
    emitter.instruction("cmp r13, r12");                                        // does one run span the whole payload?
    emitter.instruction(&format!("jge {passes_done}"));                         // the source buffer is sorted
    emitter.instruction("xor r11d, r11d");                                      // r11 = byte offset of the next pair of runs
    emitter.label(&run);
    emitter.instruction("cmp r11, r12");                                        // has every pair been merged?
    emitter.instruction(&format!("jge {pass_done}"));                           // the pass is complete
    emitter.instruction("lea r8, [r11 + r13]");                                 // middle offset of this pair
    emitter.instruction("cmp r8, r12");                                         // does the left run reach past the payload?
    emitter.instruction("cmovg r8, r12");                                       // clip the middle offset
    emitter.instruction("lea r9, [r8 + r13]");                                  // end offset of this pair
    emitter.instruction("cmp r9, r12");                                         // does the right run reach past the payload?
    emitter.instruction("cmovg r9, r12");                                       // clip the end offset
    emitter.instruction("lea rsi, [r14 + r11]");                                // rsi = left cursor
    emitter.instruction("add r8, r14");                                         // r8 = end of the left run
    emitter.instruction("mov rdi, r8");                                         // rdi = right cursor
    emitter.instruction("add r9, r14");                                         // r9 = end of the right run
    emitter.instruction("lea r10, [r15 + r11]");                                // r10 = destination cursor
    emitter.instruction("cmp rdi, r9");                                         // is there a right run at all?
    emitter.instruction(&format!("jae {drain_left}"));                          // a lone run is only copied
    emitter.instruction("mov rax, QWORD PTR [rdi - 8]");                        // last element of the left run
    emitter.instruction("cmp rax, QWORD PTR [rdi]");                            // do the runs already follow each other in order?
    emitter.instruction(&format!("{in_order} {drain_left}"));                   // copy both without merging

    // -- take the next element from either run without a data-dependent branch --
    emitter.label(&merge_loop);
    emitter.instruction("cmp rsi, r8");                                         // is the left run exhausted?
    emitter.instruction(&format!("jae {drain_left}"));                          // finish with the right run
    emitter.instruction("cmp rdi, r9");                                         // is the right run exhausted?
    emitter.instruction(&format!("jae {drain_left}"));                          // finish with the left run
    emitter.instruction("mov rax, QWORD PTR [rsi]");                            // rax = left head
    emitter.instruction("mov rdx, QWORD PTR [rdi]");                            // rdx = right head
    emitter.instruction("xor ecx, ecx");                                        // clear the selection before setcc writes its low byte
    emitter.instruction("cmp rdx, rax");                                        // must the right head go first?
    emitter.instruction(&format!("{right_first} cl"));                          // rcx = 1 when the right head is taken
    emitter.instruction(&format!("{take_right} rax, rdx"));                     // rax = the element taken
    emitter.instruction("mov QWORD PTR [r10], rax");                            // append it to the destination
    emitter.instruction("add r10, 8");                                          // advance the destination cursor
    emitter.instruction("lea rdi, [rdi + rcx * 8]");                            // advance the right cursor when it was taken
    emitter.instruction("xor ecx, 1");                                          // invert the selection
    emitter.instruction("lea rsi, [rsi + rcx * 8]");                            // advance the left cursor otherwise
    emitter.instruction(&format!("jmp {merge_loop}"));                          // select the next element

    // -- copy whatever remains of the run that was not exhausted --
    emitter.label(&drain_left);
    emitter.instruction("cmp rsi, r8");                                         // any left-run element remaining?
    emitter.instruction(&format!("jae {drain_right}"));                         // continue with the right run
    emitter.instruction("mov rax, QWORD PTR [rsi]");                            // read the next left element
    emitter.instruction("mov QWORD PTR [r10], rax");                            // append it to the destination
    emitter.instruction("add rsi, 8");                                          // advance the left cursor
    emitter.instruction("add r10, 8");                                          // advance the destination cursor
    emitter.instruction(&format!("jmp {drain_left}"));                          // keep draining the left run
    emitter.label(&drain_right);
    emitter.instruction("cmp rdi, r9");                                         // any right-run element remaining?
    emitter.instruction(&format!("jae {run_next}"));                            // this pair is merged
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // read the next right element
    emitter.instruction("mov QWORD PTR [r10], rax");                            // append it to the destination
    emitter.instruction("add rdi, 8");                                          // advance the right cursor
    emitter.instruction("add r10, 8");                                          // advance the destination cursor
    emitter.instruction(&format!("jmp {drain_right}"));                         // keep draining the right run
    emitter.label(&run_next);
    emitter.instruction("mov r11, r9");                                         // the next pair starts where this one ended
    emitter.instruction("sub r11, r14");                                        // turn that end back into a byte offset
    emitter.instruction(&format!("jmp {run}"));                                 // merge the next pair

    // -- the destination becomes the next source, and runs are twice as wide --
    emitter.label(&pass_done);
    emitter.instruction("xchg r14, r15");                                       // swap the source and destination buffers
    emitter.instruction("add r13, r13");                                        // double the run width
    emitter.instruction(&format!("jmp {pass}"));                                // start the next pass

    // -- bring the result back into the array when the last pass left it in the scratch block --
    emitter.label(&passes_done);
    emitter.instruction("cmp r14, rbx");                                        // is the result already in the array?
    emitter.instruction(&format!("je {release}"));                              // nothing to copy
    emitter.instruction("mov rsi, r14");                                        // rsi = sorted scratch cursor
    emitter.instruction("lea r8, [r14 + r12]");                                 // end of the sorted scratch block
    emitter.instruction("mov rdi, rbx");                                        // rdi = array cursor
    emitter.label(&copy_back);
    emitter.instruction("cmp rsi, r8");                                         // has every element been copied?
    emitter.instruction(&format!("jae {release}"));                             // the array holds the sorted payload
    emitter.instruction("mov rax, QWORD PTR [rsi]");                            // read the next sorted element
    emitter.instruction("mov QWORD PTR [rdi], rax");                            // store it into the array
    emitter.instruction("add rsi, 8");                                          // advance the scratch cursor
    emitter.instruction("add rdi, 8");                                          // advance the array cursor
    emitter.instruction(&format!("jmp {copy_back}"));                           // continue copying
    emitter.label(&release);
    emitter.instruction("mov rdi, QWORD PTR [rsp]");                            // recover the scratch block
    emitter.bl_c("free");                                                       // release the merge scratch block
    emitter.instruction("add rsp, 8");                                          // drop the scratch slot
    emitter.instruction("pop r15");                                             // restore r15
    emitter.instruction("pop r14");                                             // restore r14
    emitter.instruction("pop r13");                                             // restore r13
    emitter.instruction("pop r12");                                             // restore r12
    emitter.instruction("pop rbx");                                             // restore rbx
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // the payload is sorted
}
