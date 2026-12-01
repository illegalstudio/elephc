//! Purpose:
//! Emits the `__rt_sort_int` / `__rt_rsort_int` entry stubs and their integer comparison thunks.
//! Both sort an indexed array of 8-byte payload slots in place through `__rt_merge_sort`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Integers that compare equal are indistinguishable, so stability is not observable here;
//!   the shared merge sort still guarantees `O(n log n)` comparisons on every input, including
//!   sorted, reversed and all-equal arrays that made the former insertion sort quadratic.
//! - The thunk compares the two slots as signed 64-bit values. Pointer-sized payloads (objects)
//!   reach `usort` through `__rt_usort`, never through these thunks.
//! - The entry stubs only load the merge-sort arguments and tail-call, so they need no frame.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_sort_int` (ascending) or `__rt_rsort_int` (descending) and its comparison thunk.
///
/// Input: AArch64 `x0` / x86_64 `rdi` = indexed-array pointer. The payload is reordered in
/// place; arrays shorter than two elements return without allocating.
pub fn emit_sort_int(emitter: &mut Emitter, reverse: bool) {
    let label = if reverse { "__rt_rsort_int" } else { "__rt_sort_int" };
    let thunk = if reverse { "__rt_msort_cmp_int_desc" } else { "__rt_msort_cmp_int_asc" };
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", label));
    emitter.label_global(label);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x1, [x0]");                                // x1 = element count from the array header
            emitter.instruction("lsl x1, x1, #3");                              // x1 = payload size in bytes (8-byte slots)
            emitter.instruction("add x0, x0, #24");                             // x0 = first payload slot, past the array header
            emitter.instruction("mov x2, #8");                                  // element size in bytes
            abi::emit_symbol_address(emitter, "x3", thunk);
            emitter.instruction("mov x4, #0");                                  // no user comparator for a plain sort
            emitter.instruction("mov x5, #0");                                  // no capture environment either
            emitter.instruction("b __rt_merge_sort");                           // tail-call the shared stable merge sort
        }
        Arch::X86_64 => {
            emitter.instruction("mov rsi, QWORD PTR [rdi]");                    // rsi = element count from the array header
            emitter.instruction("shl rsi, 3");                                  // rsi = payload size in bytes (8-byte slots)
            emitter.instruction("add rdi, 24");                                 // rdi = first payload slot, past the array header
            emitter.instruction("mov edx, 8");                                  // element size in bytes
            abi::emit_symbol_address(emitter, "rcx", thunk);
            emitter.instruction("xor r8d, r8d");                                // no user comparator for a plain sort
            emitter.instruction("xor r9d, r9d");                                // no capture environment either
            emitter.instruction("jmp __rt_merge_sort");                         // tail-jump into the shared stable merge sort
        }
    }

    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", thunk));
    emitter.label_global(thunk);
    let (first, second) = if reverse { ("lt", "gt") } else { ("gt", "lt") };
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x0]");                                // x9 = left slot value
            emitter.instruction("ldr x10, [x1]");                               // x10 = right slot value
            emitter.instruction("cmp x9, x10");                                 // compare the two signed integers
            emitter.instruction(&format!("cset x0, {}", first));                // x0 = 1 when the left slot must move behind the right one
            emitter.instruction(&format!("cset x11, {}", second));              // x11 = 1 when the left slot is already ordered before it
            emitter.instruction("sub x0, x0, x11");                             // x0 = +1, 0 or -1 as the three-way result
            emitter.instruction("ret");                                         // return the comparison to the merge loop
        }
        Arch::X86_64 => {
            let (set_first, set_second) = if reverse { ("setl", "setg") } else { ("setg", "setl") };
            emitter.instruction("mov r8, QWORD PTR [rdi]");                     // r8 = left slot value
            emitter.instruction("mov r9, QWORD PTR [rsi]");                     // r9 = right slot value
            emitter.instruction("xor eax, eax");                                // clear the result before setcc writes its low byte
            emitter.instruction("xor edx, edx");                                // clear the second flag register the same way
            emitter.instruction("cmp r8, r9");                                  // compare the two signed integers
            emitter.instruction(&format!("{} al", set_first));                  // al = 1 when the left slot must move behind the right one
            emitter.instruction(&format!("{} dl", set_second));                 // dl = 1 when the left slot is already ordered before it
            emitter.instruction("sub rax, rdx");                                // rax = +1, 0 or -1 as the three-way result
            emitter.instruction("ret");                                         // return the comparison to the merge loop
        }
    }
}
