//! Purpose:
//! Emits the `__rt_sort_str` / `__rt_rsort_str` entry stubs and their string comparison thunks.
//! Both sort an indexed string array of 16-byte `[ptr:8][len:8]` slots in place through
//! `__rt_merge_sort`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - The thunk orders two strings with `__rt_str_smart_cmp`, PHP's `zendi_smart_strcmp`, which is
//!   what `sort()` uses under the default `SORT_REGULAR` flag: two numeric strings compare as
//!   numbers (`"9" < "10"`, `"1e1" == "10"`), anything else byte by byte.
//! - Strings that compare equal can be different byte sequences (`"10"` and `"1e1"`), so the
//!   merge sort's stability is observable here and matches PHP 8's stable `sort()`.
//! - `rsort()` negates the three-way result instead of swapping the operands, so equal elements
//!   keep their original order in both directions, like PHP's reverse comparison.
//! - The entry stubs only load the merge-sort arguments and tail-call, so they need no frame.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_sort_str` (ascending) or `__rt_rsort_str` (descending) and its comparison thunk.
///
/// Input: AArch64 `x0` / x86_64 `rdi` = indexed string-array pointer. The 16-byte slots are
/// permuted in place, so string ownership stays with the array and no refcount traffic occurs.
pub fn emit_sort_str(emitter: &mut Emitter, reverse: bool) {
    let label = if reverse { "__rt_rsort_str" } else { "__rt_sort_str" };
    let thunk = if reverse { "__rt_msort_cmp_str_desc" } else { "__rt_msort_cmp_str_asc" };
    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", label));
    emitter.label_global(label);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("ldr x1, [x0]");                                // x1 = element count from the array header
            emitter.instruction("lsl x1, x1, #4");                              // x1 = payload size in bytes (16-byte slots)
            emitter.instruction("add x0, x0, #24");                             // x0 = first payload slot, past the array header
            emitter.instruction("mov x2, #16");                                 // element size in bytes
            abi::emit_symbol_address(emitter, "x3", thunk);
            emitter.instruction("mov x4, #0");                                  // no user comparator for a plain sort
            emitter.instruction("mov x5, #0");                                  // no capture environment either
            emitter.instruction("b __rt_merge_sort");                           // tail-call the shared stable merge sort
        }
        Arch::X86_64 => {
            emitter.instruction("mov rsi, QWORD PTR [rdi]");                    // rsi = element count from the array header
            emitter.instruction("shl rsi, 4");                                  // rsi = payload size in bytes (16-byte slots)
            emitter.instruction("add rdi, 24");                                 // rdi = first payload slot, past the array header
            emitter.instruction("mov edx, 16");                                 // element size in bytes
            abi::emit_symbol_address(emitter, "rcx", thunk);
            emitter.instruction("xor r8d, r8d");                                // no user comparator for a plain sort
            emitter.instruction("xor r9d, r9d");                                // no capture environment either
            emitter.instruction("jmp __rt_merge_sort");                         // tail-jump into the shared stable merge sort
        }
    }

    emitter.blank();
    emitter.comment(&format!("--- runtime: {} ---", thunk));
    emitter.label_global(thunk);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save the frame linkage around the nested comparison call
            emitter.instruction("mov x29, sp");                                 // establish the thunk frame pointer
            emitter.instruction("mov x9, x0");                                  // x9 = left slot address
            emitter.instruction("mov x10, x1");                                 // x10 = right slot address
            emitter.instruction("ldr x1, [x9]");                                // smart_cmp left pointer
            emitter.instruction("ldr x2, [x9, #8]");                            // smart_cmp left length
            emitter.instruction("ldr x3, [x10]");                               // smart_cmp right pointer
            emitter.instruction("ldr x4, [x10, #8]");                           // smart_cmp right length
            emitter.instruction("bl __rt_str_smart_cmp");                       // x0 = PHP's three-way string ordering of the two slots
            if reverse {
                emitter.instruction("neg x0, x0");                              // descending order reverses the PHP comparison result
            }
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore the frame linkage
            emitter.instruction("ret");                                         // return the comparison to the merge loop
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer, which also aligns the stack for the call
            emitter.instruction("mov rbp, rsp");                                // establish the thunk frame pointer
            emitter.instruction("mov r8, rdi");                                 // r8 = left slot address
            emitter.instruction("mov r9, rsi");                                 // r9 = right slot address
            emitter.instruction("mov rdi, QWORD PTR [r8]");                     // smart_cmp left pointer
            emitter.instruction("mov rsi, QWORD PTR [r8 + 8]");                 // smart_cmp left length
            emitter.instruction("mov rdx, QWORD PTR [r9]");                     // smart_cmp right pointer
            emitter.instruction("mov rcx, QWORD PTR [r9 + 8]");                 // smart_cmp right length
            emitter.instruction("call __rt_str_smart_cmp");                     // rax = PHP's three-way string ordering of the two slots
            if reverse {
                emitter.instruction("neg rax");                                 // descending order reverses the PHP comparison result
            }
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // return the comparison to the merge loop
        }
    }
}
