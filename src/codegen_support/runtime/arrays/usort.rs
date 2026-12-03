//! Purpose:
//! Emits `__rt_usort` and its comparison thunk: `usort()` over an indexed array of 8-byte
//! payload slots (integers and object pointers), sorted through `__rt_merge_sort`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The sort is stable and performs at most `n * ceil(log2 n)` comparator calls, so a callback
//!   that costs a microsecond no longer turns a 100k-element array into a minute-long bubble sort.
//! - The comparator is called as `callback(a, b[, env])` and its integer result decides the
//!   order: a positive result moves `a` behind `b`, anything else keeps the original order.
//!   An inconsistent comparator (one that answers "greater" both ways, `<=>` against `NAN`) can
//!   only yield some permutation of the slots: the merge passes are bounded and read the array
//!   until the last step, so nothing loops, nothing is lost and nothing is duplicated.
//! - A comparator that throws leaves the array in its original order, as `usort()` in PHP does.
//! - Slots are permuted in place at the end, so ownership stays with the array.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// usort: sort an array of 8-byte slots in-place using a user-defined comparison callback.
///
/// Input: AArch64 `x0` / x86_64 `rdi` = callback address, `x1` / `rsi` = array pointer,
/// `x2` / `rdx` = optional callback environment pointer (0 when the callback has none).
/// Output: none; the array payload is reordered in place. Arrays shorter than two elements
/// return without calling the comparator.
pub fn emit_usort(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: usort ---");
    emitter.label_global("__rt_usort");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x4, x0");                                  // user comparator address for the thunk
            emitter.instruction("mov x5, x2");                                  // optional capture environment for the thunk
            emitter.instruction("ldr x6, [x1]");                                // x6 = element count from the array header
            emitter.instruction("lsl x6, x6, #3");                              // x6 = payload size in bytes (8-byte slots)
            emitter.instruction("add x0, x1, #24");                             // x0 = first payload slot, past the array header
            emitter.instruction("mov x1, x6");                                  // x1 = payload size in bytes
            emitter.instruction("mov x2, #8");                                  // element size in bytes
            abi::emit_symbol_address(emitter, "x3", "__rt_msort_cmp_user");
            emitter.instruction("b __rt_merge_sort");                           // tail-call the shared stable merge sort
        }
        Arch::X86_64 => {
            emitter.instruction("mov r8, rdi");                                 // user comparator address for the thunk
            emitter.instruction("mov r9, rdx");                                 // optional capture environment for the thunk
            emitter.instruction("mov rdi, rsi");                                // rdi = array pointer
            emitter.instruction("mov rsi, QWORD PTR [rdi]");                    // rsi = element count from the array header
            emitter.instruction("shl rsi, 3");                                  // rsi = payload size in bytes (8-byte slots)
            emitter.instruction("add rdi, 24");                                 // rdi = first payload slot, past the array header
            emitter.instruction("mov edx, 8");                                  // element size in bytes
            abi::emit_symbol_address(emitter, "rcx", "__rt_msort_cmp_user");
            emitter.instruction("jmp __rt_merge_sort");                         // tail-jump into the shared stable merge sort
        }
    }

    // -- thunk: call the user comparator with the two slot values and the environment --
    emitter.blank();
    emitter.comment("--- runtime: msort_cmp_user ---");
    emitter.label_global("__rt_msort_cmp_user");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save the frame linkage around the comparator call
            emitter.instruction("mov x29, sp");                                 // establish the thunk frame pointer
            emitter.instruction("mov x9, x2");                                  // x9 = user comparator address
            emitter.instruction("mov x10, x3");                                 // x10 = capture environment
            emitter.instruction("ldr x0, [x0]");                                // comparator argument a: the left slot value
            emitter.instruction("ldr x1, [x1]");                                // comparator argument b: the right slot value
            emitter.instruction("mov x2, x10");                                 // pass the capture environment after the compared pair
            emitter.instruction("blr x9");                                      // x0 = comparator(a, b)
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore the frame linkage
            emitter.instruction("ret");                                         // return the comparator result to the merge loop
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer, which also aligns the stack for the call
            emitter.instruction("mov rbp, rsp");                                // establish the thunk frame pointer
            emitter.instruction("mov rax, rdx");                                // rax = user comparator address
            emitter.instruction("mov rdx, rcx");                                // pass the capture environment after the compared pair
            emitter.instruction("mov rdi, QWORD PTR [rdi]");                    // comparator argument a: the left slot value
            emitter.instruction("mov rsi, QWORD PTR [rsi]");                    // comparator argument b: the right slot value
            emitter.instruction("call rax");                                    // rax = comparator(a, b)
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // return the comparator result to the merge loop
        }
    }
}
