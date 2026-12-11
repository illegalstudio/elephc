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
    emitter.comment("--- runtime: msort_cmp_user_str ---");
    emitter.label_global("__rt_msort_cmp_user_str");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save the frame linkage around the comparator call
            emitter.instruction("mov x29, sp");                                 // establish the thunk frame pointer
            emitter.instruction("mov x9, x2");                                  // x9 = user comparator address
            emitter.instruction("mov x10, x3");                                 // x10 = capture environment
            emitter.instruction("mov x11, x1");                                 // x11 = right slot address
            emitter.instruction("ldr x2, [x11]");                               // comparator argument b: right string pointer
            emitter.instruction("ldr x3, [x11, #8]");                           // comparator argument b: right string length
            emitter.instruction("ldr x1, [x0, #8]");                            // comparator argument a: left string length
            emitter.instruction("ldr x0, [x0]");                                // comparator argument a: left string pointer
            emitter.instruction("mov x4, x10");                                 // pass the capture environment after the compared string pair
            emitter.instruction("blr x9");                                      // x0 = comparator(a, b)
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore the frame linkage
            emitter.instruction("ret");                                         // return the comparator result to the merge loop
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer, which also aligns the stack for the call
            emitter.instruction("mov rbp, rsp");                                // establish the thunk frame pointer
            emitter.instruction("mov rax, rdx");                                // rax = user comparator address
            emitter.instruction("mov r8, rcx");                                 // pass the capture environment after the compared string pair
            emitter.instruction("mov r10, rsi");                                // r10 = right slot address
            emitter.instruction("mov rsi, QWORD PTR [rdi + 8]");                // comparator argument a: left string length
            emitter.instruction("mov rdi, QWORD PTR [rdi]");                    // comparator argument a: left string pointer
            emitter.instruction("mov rdx, QWORD PTR [r10]");                    // comparator argument b: right string pointer
            emitter.instruction("mov rcx, QWORD PTR [r10 + 8]");                // comparator argument b: right string length
            emitter.instruction("call rax");                                    // rax = comparator(a, b)
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // return the comparator result to the merge loop
        }
    }
}
