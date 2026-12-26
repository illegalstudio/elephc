//! Purpose:
//! Reorders a hash by value with PHP's `zend_sort()` comparison schedule.
//!
//! Called from:
//! - `__rt_hash_sort_links`, for every `asort()` and `arsort()` mode, `$flags` included.
//!
//! Key details:
//! - A flagged sort compares through the compiled comparator, which reaches its box slots
//!   through `x21` on AArch64 and `r14` on x86_64. Compiled code clobbers `r14`, so each x86_64
//!   comparison saves it.
//! - Objects, arrays and NaN can compare as greater in both directions, so PHP's result depends on
//!   which pairs are compared. The entries are sorted by the engine behind `sort()`, which
//!   keeps equal values in their original order.
//! - The entry's order buffer is shaped as an indexed array: the count at offset 0 and one
//!   entry address per slot from offset 24. Links are written only after the sort returns. A
//!   value comparison that throws is absorbed by `__rt_sort_guarded_compare`, so the sort
//!   returns and the table is relinked before the exception is raised.
//! - The buffer stays owned by the entry.

use crate::codegen_support::runtime::arrays::hash_layout;
use crate::codegen_support::{emit::Emitter, platform::Arch};

use super::{MODE_FLAGGED_VALUE, MODE_VALUE_ASCENDING};

/// Emits `__rt_hash_sort_zend` and the four entry comparators it sorts with.
pub(super) fn emit(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_aarch64(emitter);
            emit_comparators_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_x86_64(emitter);
            emit_comparators_x86_64(emitter);
        }
    }
}

/// Emits the AArch64 routine: `x0` the table, `x1` the mode, `x2` the order buffer.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_zend ---");
    emitter.label_global("__rt_hash_sort_zend");
    // -- set up the frame --
    emitter.instruction("sub sp, sp, #48");                                     // reserve the table, buffer and frame record
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the frame pointer
    emitter.instruction("stp x0, x2, [sp]");                                    // keep the table and the order buffer

    // -- record one entry address per slot, in the current order --
    hash_layout::emit_entries(emitter, "x9", "x0");
    emitter.instruction("ldr x10, [x0, #24]");                                  // start at the head slot index
    emitter.instruction("mov x11, #0");                                         // no entry recorded yet
    emitter.instruction("add x13, x2, #24");                                    // address the first buffer slot
    emitter.label("__rt_hsz_fill");
    emitter.instruction("cmn x10, #1");                                         // is this the end of the chain?
    emitter.instruction("b.eq __rt_hsz_filled");                                // every entry is recorded
    emitter.instruction("add x12, x9, x10, lsl #6");                            // address the entry
    emitter.instruction("str x12, [x13, x11, lsl #3]");                         // record it
    emitter.instruction("ldr x10, [x12, #56]");                                 // follow its next link
    emitter.instruction("add x11, x11, #1");                                    // count the entry
    emitter.instruction("b __rt_hsz_fill");                                     // continue along the chain
    emitter.label("__rt_hsz_filled");
    emitter.instruction("str x11, [x2]");                                       // publish the slot count
    emitter.instruction("tbnz x1, #6, __rt_hsz_flagged");                       // a $flags sort compares through its comparator
    emitter.instruction("tbnz x1, #2, __rt_hsz_user");                          // uasort() and uksort() call the user comparator
    emitter.instruction("and x1, x1, #1");                                      // select the direction
    emitter.instruction("mov x0, x2");                                          // sort the buffer as an array of entries
    emitter.instruction("bl __rt_sort_hash_entries");                           // apply zend_sort's schedule
    emitter.instruction("b __rt_hsz_sorted");                                   // link the sorted entries
    emitter.label("__rt_hsz_flagged");
    emitter.instruction("and x1, x1, #1");                                      // select the direction
    emitter.instruction("mov x0, x2");                                          // sort the buffer as an array of entries
    emitter.instruction("bl __rt_sort_hash_entries_flagged");                   // same schedule under $flags
    emitter.instruction("b __rt_hsz_sorted");                                   // link the sorted entries
    emitter.label("__rt_hsz_user");
    emitter.instruction("mov x0, x2");                                          // sort the buffer as an array of entries
    emitter.instruction("tbnz x1, #4, __rt_hsz_user_boxed");                    // mixed keys are boxed for the comparator
    emitter.instruction("tbnz x1, #1, __rt_hsz_user_value");                    // uasort() compares values
    emitter.instruction("bl __rt_sort_hash_entries_user_key");                  // same schedule over keys
    emitter.instruction("b __rt_hsz_sorted");                                   // link the sorted entries
    emitter.label("__rt_hsz_user_value");
    emitter.instruction("bl __rt_sort_hash_entries_user_value");                // same schedule over values
    emitter.instruction("b __rt_hsz_sorted");                                   // link the sorted entries
    emitter.label("__rt_hsz_user_boxed");
    emitter.instruction("bl __rt_sort_hash_entries_user_key_boxed");            // same schedule over boxed keys
    emitter.label("__rt_hsz_sorted");

    // -- link the entries in their sorted order --
    emitter.instruction("ldp x0, x2, [sp]");                                    // recover the table and the buffer
    hash_layout::emit_entries(emitter, "x9", "x0");
    emitter.instruction("ldr x10, [x2]");                                       // load the slot count, at least two
    emitter.instruction("add x14, x2, #24");                                    // address the first buffer slot
    emitter.instruction("mov x11, #0");                                         // start at the first sorted entry
    emitter.instruction("mov x15, #-1");                                        // the head has no predecessor index
    emitter.instruction("mov x16, #0");                                         // nor a predecessor entry
    emitter.label("__rt_hsz_link");
    emitter.instruction("cmp x11, x10");                                        // have all entries been linked?
    emitter.instruction("b.ge __rt_hsz_linked");                                // terminate the chain
    emitter.instruction("ldr x12, [x14, x11, lsl #3]");                         // load this position's entry
    emitter.instruction("sub x13, x12, x9");                                    // byte offset within the entry storage
    emitter.instruction("lsr x13, x13, #6");                                    // slot index of the entry
    emitter.instruction("str x15, [x12, #48]");                                 // publish its prev link
    emitter.instruction("cbz x16, __rt_hsz_head");                              // the first entry becomes the head
    emitter.instruction("str x13, [x16, #56]");                                 // publish the predecessor's next link
    emitter.instruction("b __rt_hsz_advance");                                  // continue with the next position
    emitter.label("__rt_hsz_head");
    emitter.instruction("str x13, [x0, #24]");                                  // publish the head in the table header
    emitter.label("__rt_hsz_advance");
    emitter.instruction("mov x15, x13");                                        // this entry is the next predecessor
    emitter.instruction("mov x16, x12");                                        // with its address
    emitter.instruction("add x11, x11, #1");                                    // advance to the next position
    emitter.instruction("b __rt_hsz_link");                                     // continue linking
    emitter.label("__rt_hsz_linked");
    emitter.instruction("str x15, [x0, #32]");                                  // publish the tail in the table header
    emitter.instruction("mov x13, #-1");                                        // materialize the end-of-chain sentinel
    emitter.instruction("str x13, [x16, #56]");                                 // terminate the forward chain
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return with the table reordered
}

/// Emits the AArch64 comparators over two entry addresses; descending negates the order.
fn emit_comparators_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_hash_compare_slots");
    // -- compare the two entries in ascending order --
    emitter.instruction(&format!("mov x2, #{MODE_VALUE_ASCENDING}"));           // compare the two entry values
    emitter.instruction("b __rt_hash_sort_compare_entries");                    // return PHP's sorting order
    emitter.blank();
    emitter.label_global("__rt_hash_compare_slots_desc");
    // -- set up the frame --
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save the frame record
    emitter.instruction(&format!("mov x2, #{MODE_VALUE_ASCENDING}"));           // compare the two entry values
    emitter.instruction("bl __rt_hash_sort_compare_entries");                   // obtain the ascending order
    emitter.instruction("neg x0, x0");                                          // reverse it for arsort()
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the frame record
    emitter.instruction("ret");                                                 // return the reversed order
    emitter.blank();
    emitter.label_global("__rt_hash_compare_slots_flagged");
    // -- compare the two entries under $flags --
    emitter.instruction(&format!("mov x2, #{MODE_FLAGGED_VALUE}"));             // compare the two values under $flags
    emitter.instruction("b __rt_hash_sort_compare_entries");                    // return the comparator's order
    emitter.blank();
    emitter.label_global("__rt_hash_compare_slots_flagged_desc");
    // -- set up the frame --
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save the frame record
    emitter.instruction(&format!("mov x2, #{MODE_FLAGGED_VALUE}"));             // compare the two values under $flags
    emitter.instruction("bl __rt_hash_sort_compare_entries");                   // obtain the ascending order
    emitter.instruction("neg x0, x0");                                          // reverse it for arsort()
    // -- restore the frame and return --
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the frame record
    emitter.instruction("ret");                                                 // return the reversed order
}

/// Emits the x86_64 routine: `rdi` the table, `rsi` the mode, `rdx` the order buffer.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_sort_zend ---");
    emitter.label_global("__rt_hash_sort_zend");
    // -- set up the frame --
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve the table, buffer and saved register
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the table
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the order buffer
    emitter.instruction("mov QWORD PTR [rbp - 24], r14");                       // save the register a $flags sort borrows
    emitter.instruction("mov r14, rcx");                                        // its comparisons find the box slots there

    // -- record one entry address per slot, in the current order --
    hash_layout::emit_entries(emitter, "r8", "rdi");
    emitter.instruction("mov r9, QWORD PTR [rdi + 24]");                        // start at the head slot index
    emitter.instruction("xor ecx, ecx");                                        // no entry recorded yet
    emitter.label("__rt_hsz_fill");
    emitter.instruction("cmp r9, -1");                                          // is this the end of the chain?
    emitter.instruction("je __rt_hsz_filled");                                  // every entry is recorded
    emitter.instruction("mov r10, r9");                                         // copy the slot index
    emitter.instruction("shl r10, 6");                                          // scale it to an entry offset
    emitter.instruction("add r10, r8");                                         // address the entry
    emitter.instruction("mov QWORD PTR [rdx + rcx * 8 + 24], r10");             // record it
    emitter.instruction("mov r9, QWORD PTR [r10 + 56]");                        // follow its next link
    emitter.instruction("add rcx, 1");                                          // count the entry
    emitter.instruction("jmp __rt_hsz_fill");                                   // continue along the chain
    emitter.label("__rt_hsz_filled");
    emitter.instruction("mov QWORD PTR [rdx], rcx");                            // publish the slot count
    emitter.instruction("mov rdi, rdx");                                        // sort the buffer as an array of entries
    emitter.instruction("test rsi, 64");                                        // does this sort compare under $flags?
    emitter.instruction("jnz __rt_hsz_flagged");                                // then through its comparator
    emitter.instruction("test rsi, 4");                                         // is there a user comparator?
    emitter.instruction("jnz __rt_hsz_user");                                   // uasort() and uksort() call it
    emitter.instruction("and esi, 1");                                          // select the direction
    emitter.instruction("call __rt_sort_hash_entries");                         // apply zend_sort's schedule
    emitter.instruction("jmp __rt_hsz_sorted");                                 // link the sorted entries
    emitter.label("__rt_hsz_flagged");
    emitter.instruction("and esi, 1");                                          // select the direction
    emitter.instruction("call __rt_sort_hash_entries_flagged");                 // same schedule under $flags
    emitter.instruction("jmp __rt_hsz_sorted");                                 // link the sorted entries
    emitter.label("__rt_hsz_user");
    emitter.instruction("test rsi, 16");                                        // are mixed keys boxed for the comparator?
    emitter.instruction("jnz __rt_hsz_user_boxed");                             // sort over boxed keys
    emitter.instruction("test rsi, 2");                                         // does uasort() compare values?
    emitter.instruction("jnz __rt_hsz_user_value");                             // sort over values
    emitter.instruction("xor esi, esi");                                        // the user comparator owns the direction
    emitter.instruction("call __rt_sort_hash_entries_user_key");                // same schedule over keys
    emitter.instruction("jmp __rt_hsz_sorted");                                 // link the sorted entries
    emitter.label("__rt_hsz_user_value");
    emitter.instruction("xor esi, esi");                                        // the user comparator owns the direction
    emitter.instruction("call __rt_sort_hash_entries_user_value");              // same schedule over values
    emitter.instruction("jmp __rt_hsz_sorted");                                 // link the sorted entries
    emitter.label("__rt_hsz_user_boxed");
    emitter.instruction("xor esi, esi");                                        // the user comparator owns the direction
    emitter.instruction("call __rt_sort_hash_entries_user_key_boxed");          // same schedule over boxed keys
    emitter.label("__rt_hsz_sorted");

    // -- link the entries in their sorted order --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // recover the table
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // recover the buffer
    hash_layout::emit_entries(emitter, "r8", "rdi");
    emitter.instruction("xor ecx, ecx");                                        // start at the first sorted entry
    emitter.instruction("mov r9, -1");                                          // the head has no predecessor index
    emitter.instruction("xor r11d, r11d");                                      // nor a predecessor entry
    emitter.label("__rt_hsz_link");
    emitter.instruction("cmp rcx, QWORD PTR [rdx]");                            // have all entries been linked?
    emitter.instruction("jge __rt_hsz_linked");                                 // terminate the chain
    emitter.instruction("mov r10, QWORD PTR [rdx + rcx * 8 + 24]");             // load this position's entry
    emitter.instruction("mov rax, r10");                                        // copy the entry address
    emitter.instruction("sub rax, r8");                                         // byte offset within the entry storage
    emitter.instruction("shr rax, 6");                                          // slot index of the entry
    emitter.instruction("mov QWORD PTR [r10 + 48], r9");                        // publish its prev link
    emitter.instruction("test r11, r11");                                       // is this the first entry?
    emitter.instruction("jz __rt_hsz_head");                                    // then it becomes the head
    emitter.instruction("mov QWORD PTR [r11 + 56], rax");                       // publish the predecessor's next link
    emitter.instruction("jmp __rt_hsz_advance");                                // continue with the next position
    emitter.label("__rt_hsz_head");
    emitter.instruction("mov QWORD PTR [rdi + 24], rax");                       // publish the head in the table header
    emitter.label("__rt_hsz_advance");
    emitter.instruction("mov r9, rax");                                         // this entry is the next predecessor
    emitter.instruction("mov r11, r10");                                        // with its address
    emitter.instruction("add rcx, 1");                                          // advance to the next position
    emitter.instruction("jmp __rt_hsz_link");                                   // continue linking
    emitter.label("__rt_hsz_linked");
    emitter.instruction("mov QWORD PTR [rdi + 32], r9");                        // publish the tail in the table header
    emitter.instruction("mov QWORD PTR [r11 + 56], -1");                        // terminate the forward chain
    // -- restore the frame and return --
    emitter.instruction("mov r14, QWORD PTR [rbp - 24]");                       // restore the borrowed register
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // return with the table reordered
}

/// Emits the x86_64 comparators over two entry addresses; descending negates the order.
fn emit_comparators_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_hash_compare_slots");
    // -- compare the two entries in ascending order --
    emitter.instruction(&format!("mov rdx, {MODE_VALUE_ASCENDING}"));           // compare the two entry values
    emitter.instruction("jmp __rt_hash_sort_compare_entries");                  // return PHP's sorting order
    emitter.blank();
    emitter.label_global("__rt_hash_compare_slots_desc");
    // -- set up the frame --
    emitter.instruction("push rbp");                                            // save the frame pointer and align the stack
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction(&format!("mov rdx, {MODE_VALUE_ASCENDING}"));           // compare the two entry values
    emitter.instruction("call __rt_hash_sort_compare_entries");                 // obtain the ascending order
    emitter.instruction("neg rax");                                             // reverse it for arsort()
    // -- restore the frame and return --
    emitter.instruction("pop rbp");                                             // restore the frame pointer
    emitter.instruction("ret");                                                 // return the reversed order
    for (label, descending) in [
        ("__rt_hash_compare_slots_flagged", false),
        ("__rt_hash_compare_slots_flagged_desc", true),
    ] {
        emitter.blank();
        emitter.label_global(label);
        // -- set up the frame, keeping the box slots across the compiled comparator --
        emitter.instruction("push rbp");                                        // save the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the frame pointer
        emitter.instruction("push r14");                                        // compiled code can clobber the box slot address
        emitter.instruction("sub rsp, 8");                                      // realign the stack for the call
        emitter.instruction("mov rcx, r14");                                    // pass the box slots
        emitter.instruction(&format!("mov rdx, {MODE_FLAGGED_VALUE}"));         // compare the two values under $flags
        emitter.instruction("call __rt_hash_sort_compare_entries");             // obtain the ascending order
        if descending {
            emitter.instruction("neg rax");                                     // reverse it for arsort()
        }
        // -- restore the frame and return --
        emitter.instruction("add rsp, 8");                                      // drop the alignment padding
        emitter.instruction("pop r14");                                         // restore the box slot address
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
        emitter.instruction("ret");                                             // return the order
    }
}
