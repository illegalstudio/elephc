//! Purpose:
//! Gives integer and string list sorts the same zend_sort engine the float and boxed sorts use.
//!
//! Called from:
//! - `super::emit_float_sort()`; `__rt_sort_int` / `__rt_rsort_int` and `__rt_sort_str` /
//!   `__rt_rsort_str` (in `sort_int.rs` and `sort_str.rs`) hand their array to the entries here.
//!
//! Key details:
//! - One engine (`__rt_float_sort_range` and its small-array schedule, with the original-position
//!   tiebreak) orders every element kind, so equal elements land in the same place for a
//!   builtin sort and for the `__elephc_zs_*` callback prelude. A quadratic insertion sort used
//!   to order these two kinds.
//! - Integers need no adaptation: the slot is the value, and the comparator orders two raw words.
//! - String slots are 16 bytes (`[ptr][len]`), which the 8-byte engine cannot move. The string
//!   entry therefore sorts an array of slot addresses with a comparator that dereferences them,
//!   then permutes the slots once through a temporary copy. The slots are moved, never copied
//!   or released, so no string refcount changes.
//! - Strings order by `__rt_php_compare`'s string arm (`zendi_smart_strcmp`), php's SORT_REGULAR
//!   rule, so `"10"`, `"9"` and `"1e1"` order numerically as php orders them.

use super::asm::{Asm, Cond};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits the integer and string comparators and the string slot-permuting entry.
pub(super) fn emit_int_str_sorts(a: &mut Asm<'_>) {
    emit_int_compare(a.emitter, "__rt_int_compare_slots", false);
    emit_int_compare(a.emitter, "__rt_int_compare_slots_desc", true);
    emit_str_ptr_compare(a.emitter, "__rt_str_ptr_compare_slots", false, false);
    emit_str_ptr_compare(a.emitter, "__rt_str_ptr_compare_slots_desc", true, false);
    emit_str_ptr_compare(a.emitter, "__rt_str_ptr_bytes_slots", false, true);
    emit_str_ptr_compare(a.emitter, "__rt_str_ptr_bytes_slots_desc", true, true);
    super::emit_entry(a, "__rt_sort_int_zs", "__rt_int_compare_slots", "__rt_int_compare_slots_desc");
    super::emit_entry(a, "__rt_sort_str_ptrs", "__rt_str_ptr_compare_slots", "__rt_str_ptr_compare_slots_desc");
    super::emit_entry(a, "__rt_sort_str_bytes_ptrs", "__rt_str_ptr_bytes_slots", "__rt_str_ptr_bytes_slots_desc");
    emit_str_entry(a, "__rt_sort_str_zs", "__rt_sort_str_ptrs");
    emit_str_entry(a, "__rt_sort_str_bytes_zs", "__rt_sort_str_bytes_ptrs");
}

/// Orders two raw signed words as -1, 0 or 1; the descending form reverses the result.
fn emit_int_compare(emitter: &mut Emitter, label: &str, descending: bool) {
    emitter.blank();
    emitter.comment(&format!("--- runtime: {label} ---"));
    emitter.label_global(label);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("cmp x0, x1");                                  // compare the two integer slot values
            emitter.instruction("cset x2, gt");                                 // 1 when the left value is greater
            emitter.instruction("cset x3, lt");                                 // 1 when the left value is smaller
            if descending {
                emitter.instruction("sub x0, x3, x2");                          // reversed ordering: smaller left value is "greater"
            } else {
                emitter.instruction("sub x0, x2, x3");                          // ordering as 1, 0 or -1
            }
            emitter.instruction("ret");                                         // return the ordering
        }
        Arch::X86_64 => {
            emitter.instruction("xor eax, eax");                                // clear the greater-than flag register before the compare
            emitter.instruction("xor ecx, ecx");                                // clear the less-than flag register before the compare
            emitter.instruction("cmp rdi, rsi");                                // compare the two integer slot values
            emitter.instruction("setg al");                                     // 1 when the left value is greater
            emitter.instruction("setl cl");                                     // 1 when the left value is smaller
            if descending {
                emitter.instruction("sub rcx, rax");                            // reversed ordering: smaller left value is "greater"
                emitter.instruction("mov rax, rcx");                            // move the ordering to the result register
            } else {
                emitter.instruction("sub rax, rcx");                            // ordering as 1, 0 or -1
            }
            emitter.instruction("ret");                                         // return the ordering
        }
    }
}

/// Orders two string slots given by address: php's string comparison, or plain byte order when
/// `bytes` is set (what `scandir` sorts by).
fn emit_str_ptr_compare(emitter: &mut Emitter, label: &str, descending: bool, bytes: bool) {
    let callee = if bytes { "__rt_strcmp" } else { "__rt_php_compare" };
    emitter.blank();
    emitter.comment(&format!("--- runtime: {label} ---"));
    emitter.label_global(label);
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- dereference both slots into the (tag, ptr, len) triples php_compare expects --
            if bytes {
                emitter.instruction("ldr x3, [x1]");                            // right string pointer
                emitter.instruction("ldr x4, [x1, #8]");                        // right string length
                emitter.instruction("ldr x1, [x0]");                            // left string pointer
                emitter.instruction("ldr x2, [x0, #8]");                        // left string length
            } else {
                emitter.instruction("ldr x4, [x1]");                            // right string pointer
                emitter.instruction("ldr x5, [x1, #8]");                        // right string length
                emitter.instruction("ldr x1, [x0]");                            // left string pointer
                emitter.instruction("ldr x2, [x0, #8]");                        // left string length
                emitter.instruction("mov x0, #1");                              // left operand is a string
                emitter.instruction("mov x3, #1");                              // right operand is a string
            }
            if descending {
                emitter.instruction("sub sp, sp, #16");                         // reserve the saved frame record
                emitter.instruction("stp x29, x30, [sp]");                      // save it across the nested call
                emitter.instruction("mov x29, sp");                             // establish a stable comparator frame
                abi::emit_call_label(emitter, callee);                          // ordering of the two strings
                emitter.instruction("neg x0, x0");                              // reverse php's result
                emitter.instruction("ldp x29, x30, [sp]");                      // restore the caller frame record
                emitter.instruction("add sp, sp, #16");                         // release the comparator frame
                emitter.instruction("ret");                                     // return the ordering
            } else {
                emitter.instruction(&format!("b {callee}"));                    // tail-call: its answer is ours
            }
        }
        Arch::X86_64 => {
            if bytes {
                emitter.instruction("mov rdx, QWORD PTR [rsi]");                // right string pointer
                emitter.instruction("mov rcx, QWORD PTR [rsi + 8]");            // right string length
                emitter.instruction("mov rsi, QWORD PTR [rdi + 8]");            // left string length
                emitter.instruction("mov rdi, QWORD PTR [rdi]");                // left string pointer
            } else {
                emitter.instruction("mov r8, QWORD PTR [rsi]");                 // right string pointer
                emitter.instruction("mov r9, QWORD PTR [rsi + 8]");             // right string length
                emitter.instruction("mov rsi, QWORD PTR [rdi]");                // left string pointer
                emitter.instruction("mov rdx, QWORD PTR [rdi + 8]");            // left string length
                emitter.instruction("mov edi, 1");                              // left operand is a string
                emitter.instruction("mov ecx, 1");                              // right operand is a string
            }
            if descending {
                emitter.instruction("push rbp");                                // preserve the caller frame pointer
                emitter.instruction("mov rbp, rsp");                            // establish a stable comparator frame
                abi::emit_call_label(emitter, callee);                          // ordering of the two strings
                emitter.instruction("neg rax");                                 // reverse php's result
                emitter.instruction("pop rbp");                                 // restore the caller frame pointer
                emitter.instruction("ret");                                     // return the ordering
            } else {
                emitter.instruction(&format!("jmp {callee}"));                  // tail-call: its answer is ours
            }
        }
    }
}

/// Sorts an indexed string array `(array, descending)` by ordering slot addresses, then permuting.
fn emit_str_entry(a: &mut Asm<'_>, l: &str, ptrs: &str) {
    a.begin(l);
    a.save(8, 0);
    a.save(16, 1);
    a.read(2, 0, 0);
    a.save(24, 2);
    a.cmp_imm(2, 2, Cond::Lt, &format!("{l}_done"));
    // -- one buffer: fake array header, n slot addresses, then n 16-byte slots of scratch --
    a.load(0, 24);
    a.load(1, 24);
    a.shift(0, 3, true);
    a.shift(1, 4, true);
    a.combine(0, 1, false);
    a.offset(0, 24);
    a.emitter.bl_c("malloc");                                                   // allocate the address array and the permutation scratch
    a.save_result(32);
    a.cmp_result(Cond::Ne, &format!("{l}_allocated"));
    a.jump("__rt_heap_allocation_failed");
    a.label(&format!("{l}_allocated"));
    a.load(0, 32);
    a.load(1, 24);
    a.write(1, 0, 0);
    a.load(2, 32);
    a.offset(2, 24);
    a.save(40, 2);
    a.load(3, 24);
    a.shift(3, 3, true);
    a.combine(3, 2, false);
    a.save(48, 3);
    // -- address array: entry i points at slot i --
    a.load(4, 8);
    a.offset(4, 24);
    a.imm(0, 0);
    a.label(&format!("{l}_addresses"));
    a.write(4, 2, 0);
    a.offset(2, 8);
    a.offset(4, 16);
    a.offset(0, 1);
    a.cmp(0, 1, Cond::Lt, &format!("{l}_addresses"));
    // -- order the addresses with the shared engine --
    a.load(0, 32);
    a.load(1, 16);
    abi::emit_call_label(a.emitter, ptrs);
    // -- gather the slots into scratch in sorted order --
    a.load(2, 40);
    a.load(3, 48);
    a.load(1, 24);
    a.imm(0, 0);
    a.label(&format!("{l}_gather"));
    a.read(4, 2, 0);
    a.read(5, 4, 0);
    a.write(5, 3, 0);
    a.read(5, 4, 8);
    a.write(5, 3, 8);
    a.offset(2, 8);
    a.offset(3, 16);
    a.offset(0, 1);
    a.cmp(0, 1, Cond::Lt, &format!("{l}_gather"));
    // -- write the scratch back over the array payload --
    a.load(3, 48);
    a.load(4, 8);
    a.offset(4, 24);
    a.load(1, 24);
    a.imm(0, 0);
    a.label(&format!("{l}_scatter"));
    a.read(5, 3, 0);
    a.write(5, 4, 0);
    a.read(5, 3, 8);
    a.write(5, 4, 8);
    a.offset(3, 16);
    a.offset(4, 16);
    a.offset(0, 1);
    a.cmp(0, 1, Cond::Lt, &format!("{l}_scatter"));
    a.load(0, 32);
    a.emitter.bl_c("free");                                                     // release the address array and scratch
    a.label(&format!("{l}_done"));
    abi::emit_load_int_immediate(a.emitter, abi::int_result_reg(a.emitter), 1);
    a.ret();
}
