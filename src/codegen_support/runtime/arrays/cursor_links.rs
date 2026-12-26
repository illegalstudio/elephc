//! Purpose:
//! Remembers which arrays elephc separated although PHP still shares them, so that the
//! first write to one of them rewinds its internal pointer as PHP's duplication would.
//!
//! Called from:
//! - The lowering of the preparatory layout conversions (`ArrayToHash`, `ArrayToMixed`,
//!   `HashToMixed`), the copy-on-write helpers, the paths that write a sole owner inline,
//!   and `__rt_heap_free`.
//!
//! Key details:
//! - A conversion emitted ahead of a branch or loop splits a shared array even when nothing
//!   is written. Only an array whose pointer is past the end can tell the difference, so
//!   only those are linked.
//! - Each linked array has one 16-byte raw heap record: the array and the next record of
//!   its group (a ring). `_array_link_index`, direct-mapped like the cursor table, holds
//!   each record's heap offset, so a lookup costs the same however many arrays are linked.
//! - The first cursor-table slot, which no block owns, counts the records. Zero means
//!   nothing is linked and every hook returns after one load. The web-request reset clears
//!   both tables.
//! - A write or a free removes the array from its group; a group of one is dropped. Every
//!   helper preserves all general registers.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

use super::array_cursor::{emit_slot_aarch64, emit_slot_x86_64, CURSOR_TABLE, LINK_TABLE};

/// Branches to `linked` when any array is linked, so an inline write takes its slow path.
///
/// Clobbers `scratch` and, on x86_64, the flags.
pub(crate) fn emit_branch_if_cursor_links(emitter: &mut Emitter, scratch: &str, linked: &str) {
    abi::emit_symbol_address(emitter, scratch, CURSOR_TABLE);
    match emitter.target.arch {
        Arch::AArch64 => {
            let word = format!("w{}", &scratch[1..]);
            emitter.instruction(&format!("ldr {word}, [{scratch}]"));           // head of the linked arrays
            emitter.instruction(&format!("cbnz {word}, {linked}"));             // a write must be able to unlink
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp DWORD PTR [{scratch}], 0"));      // is any array linked?
            emitter.instruction(&format!("jne {linked}"));                      // a write must be able to unlink
        }
    }
}

/// Emits the link, unlink and split helpers for the active target.
pub(super) fn emit_cursor_links(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// Saves x0-x17, x29 and x30 for a helper that must be transparent to its caller.
fn save_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #192");                                    // register frame plus two spill words
    for pair in 0..9 {
        let (a, b) = (pair * 2, pair * 2 + 1);
        emitter.instruction(&format!("stp x{a}, x{b}, [sp, #{}]", pair * 16));  // preserve a caller register pair
    }
    emitter.instruction("stp x29, x30, [sp, #144]");                            // preserve the frame and return address
}

/// Restores the registers saved by [`save_aarch64`] and returns.
fn restore_aarch64(emitter: &mut Emitter) {
    for pair in 0..9 {
        let (a, b) = (pair * 2, pair * 2 + 1);
        emitter.instruction(&format!("ldp x{a}, x{b}, [sp, #{}]", pair * 16));  // restore a caller register pair
    }
    emitter.instruction("ldp x29, x30, [sp, #144]");                            // restore the frame and return address
    emitter.instruction("add sp, sp, #192");                                    // release the register frame
    emitter.instruction("ret");                                                 // return with the caller state intact
}

/// Emits the AArch64 helpers.
fn emit_aarch64(emitter: &mut Emitter) {
    // -- record primitives: x1 = array or record --
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_link_records ---");
    // -- x1 = array, returns x9 = its record or null and x10 = its index slot --
    emitter.label_global("__rt_acl_find");
    emit_slot_aarch64(emitter, "x1", "x9", "x10", "__rt_acl_find_miss");
    abi::emit_symbol_address(emitter, "x10", CURSOR_TABLE);
    emitter.instruction("sub x9, x9, x10");                                     // slot offset shared by both side tables
    abi::emit_symbol_address(emitter, "x10", LINK_TABLE);
    emitter.instruction("add x10, x10, x9");                                    // the array's index slot
    emitter.instruction("ldr w9, [x10]");                                       // heap offset of its record
    emitter.instruction("cbz w9, __rt_acl_find_done");                          // not linked
    abi::emit_symbol_address(emitter, "x11", "_heap_buf");
    emitter.instruction("add x9, x11, x9");                                     // the record
    emitter.label("__rt_acl_find_done");
    emitter.instruction("ret");                                                 // report
    emitter.label("__rt_acl_find_miss");
    emitter.instruction("mov x9, #0");                                          // storage outside the heap is never linked
    emitter.instruction("ret");                                                 // report

    // -- x1 = array, returns x9 = a new indexed record, alone in its group --
    emitter.label_global("__rt_acl_new");
    emitter.instruction("stp x1, x30, [sp, #-16]!");                            // preserve the array and return address
    emitter.instruction("mov x0, #16");                                         // record payload
    emitter.instruction("bl __rt_heap_alloc");                                  // x0 = record
    emitter.instruction("ldr x1, [sp]");                                        // recover the array
    emitter.instruction("str x1, [x0]");                                        // array
    emitter.instruction("str x0, [x0, #8]");                                    // a ring of one
    emitter.instruction("str x0, [sp, #-16]!");                                 // keep the record
    emitter.instruction("bl __rt_acl_find");                                    // x10 = the array's index slot
    emitter.instruction("ldr x0, [sp], #16");                                   // recover the record
    abi::emit_symbol_address(emitter, "x9", "_heap_buf");
    emitter.instruction("sub x9, x0, x9");                                      // heap offset of the record
    emitter.instruction("str w9, [x10]");                                       // index it
    abi::emit_symbol_address(emitter, "x10", CURSOR_TABLE);
    emitter.instruction("ldr w9, [x10]");                                       // records in use
    emitter.instruction("add w9, w9, #1");                                      // one more
    emitter.instruction("str w9, [x10]");                                       // publish the count
    emitter.instruction("mov x9, x0");                                          // return the record
    emitter.instruction("ldp x1, x30, [sp], #16");                              // restore the return address
    emitter.instruction("ret");                                                 // done

    // -- x1 = record: take it out of the index and free it --
    emitter.label_global("__rt_acl_drop");
    emitter.instruction("stp x1, x30, [sp, #-16]!");                            // preserve the record and return address
    emitter.instruction("ldr x1, [x1]");                                        // its array
    emitter.instruction("bl __rt_acl_find");                                    // x10 = the array's index slot
    emitter.instruction("str wzr, [x10]");                                      // the array is no longer linked
    abi::emit_symbol_address(emitter, "x10", CURSOR_TABLE);
    emitter.instruction("ldr w9, [x10]");                                       // records in use
    emitter.instruction("sub w9, w9, #1");                                      // one fewer
    emitter.instruction("str w9, [x10]");                                       // publish the count
    emitter.instruction("ldr x0, [sp]");                                        // the record
    emitter.instruction("bl __rt_heap_free");                                   // release it
    emitter.instruction("ldp x1, x30, [sp], #16");                              // restore the return address
    emitter.instruction("ret");                                                 // done

    // -- x0 = source array, x1 = its separated copy --
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_link ---");
    emitter.label_global("__rt_array_cursor_link");
    save_aarch64(emitter);
    emitter.instruction("cbz x0, __rt_array_cursor_link_done");                 // nothing to carry
    emitter.instruction("cmp x0, x1");                                          // the same storage was not separated
    emitter.instruction("b.eq __rt_array_cursor_link_done");                    // nothing to carry
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_array_cursor_link_done");
    emitter.instruction("ldr w11, [x9]");                                       // source pointer
    emit_slot_aarch64(emitter, "x1", "x9", "x10", "__rt_array_cursor_link_done");
    emitter.instruction("str w11, [x9]");                                       // the copy keeps it exactly
    emitter.instruction("ldr x10, [x0]");                                       // element count
    emitter.instruction("cmp x11, x10");                                        // past the end?
    emitter.instruction("b.lo __rt_array_cursor_link_done");                    // a duplicate would keep it too
    emitter.instruction("cbz x10, __rt_array_cursor_link_done");                // an empty array has one position
    emitter.instruction("str x1, [sp, #160]");                                  // keep the copy
    emitter.instruction("mov x1, x0");                                          // source
    emitter.instruction("bl __rt_acl_find");                                    // already linked?
    emitter.instruction("cbnz x9, __rt_array_cursor_link_join");                // join its group
    emitter.instruction("bl __rt_acl_new");                                     // start a group
    emitter.label("__rt_array_cursor_link_join");
    emitter.instruction("str x9, [sp, #168]");                                  // keep the source record
    emitter.instruction("ldr x1, [sp, #160]");                                  // copy
    emitter.instruction("bl __rt_acl_new");                                     // its record
    emitter.instruction("ldr x10, [sp, #168]");                                 // source record
    emitter.instruction("ldr x11, [x10, #8]");                                 // rest of the ring
    emitter.instruction("str x11, [x9, #8]");                                  // the copy precedes it
    emitter.instruction("str x9, [x10, #8]");                                  // and follows the source
    emitter.label("__rt_array_cursor_link_done");
    restore_aarch64(emitter);

    // -- x0 = array about to be written (rewinds) or freed (does not) --
    for (name, rewind) in [("__rt_array_cursor_leave", true), ("__rt_array_cursor_forget", false)] {
        emitter.blank();
        emitter.comment(&format!("--- runtime: {} ---", &name[5..]));
        emitter.label_global(name);
        abi::emit_symbol_address(emitter, "x16", CURSOR_TABLE);
        emitter.instruction("ldr w16, [x16]");                                  // is any array linked?
        emitter.instruction(&format!("cbz w16, {name}_none"));                  // the common case
        save_aarch64(emitter);
        emitter.instruction("mov x1, x0");                                      // array
        emitter.instruction("bl __rt_acl_find");                                // its record
        emitter.instruction(&format!("cbz x9, {name}_done"));                   // not linked
        emitter.instruction("str x9, [sp, #160]");                              // keep the record
        if rewind {
            emitter.instruction("ldr x10, [x9, #8]");                          // next of the group
            emitter.instruction("cmp x10, x9");                                 // does another array remain?
            emitter.instruction(&format!("b.eq {name}_unlink"));                // no, PHP would not duplicate
            emitter.instruction("bl __rt_array_cursor_rewind");                 // PHP's duplicate starts over
            emitter.label(&format!("{name}_unlink"));
        }
        emitter.instruction("ldr x1, [sp, #160]");                              // record
        emitter.instruction("mov x9, x1");                                      // walk the ring to its predecessor
        emitter.label(&format!("{name}_prev"));
        emitter.instruction("ldr x10, [x9, #8]");                              // following member
        emitter.instruction("cmp x10, x1");                                     // back at the record?
        emitter.instruction(&format!("b.eq {name}_splice"));                    // x9 precedes it
        emitter.instruction("mov x9, x10");                                     // advance
        emitter.instruction(&format!("b {name}_prev"));                         // keep walking
        emitter.label(&format!("{name}_splice"));
        emitter.instruction("ldr x10, [x1, #8]");                              // successor in the ring
        emitter.instruction("str x10, [x9, #8]");                              // bypass the record
        emitter.instruction("str x9, [sp, #168]");                              // keep the predecessor
        emitter.instruction("bl __rt_acl_drop");                                // release the record
        emitter.instruction("ldr x1, [sp, #168]");                              // predecessor
        emitter.instruction("ldr x9, [sp, #160]");                              // the dropped record
        emitter.instruction("cmp x1, x9");                                      // was it alone?
        emitter.instruction(&format!("b.eq {name}_done"));                      // nothing else to drop
        emitter.instruction("ldr x10, [x1, #8]");                              // is the predecessor alone now?
        emitter.instruction("cmp x10, x1");                                     // a group of one links nothing
        emitter.instruction(&format!("b.ne {name}_done"));                      // others remain
        emitter.instruction("bl __rt_acl_drop");                                // release it too
        emitter.label(&format!("{name}_done"));
        restore_aarch64(emitter);
        emitter.label(&format!("{name}_none"));
        emitter.instruction("ret");                                             // nothing is linked
    }

}

/// Saves the general registers of an x86_64 helper and realigns the stack.
fn save_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    for register in ["rax", "rcx", "rdx", "rsi", "rdi", "r8", "r9", "r10", "r11"] {
        emitter.instruction(&format!("push {register}"));                       // preserve a caller register
    }
    emitter.instruction("mov rbp, rsp");                                        // frame base over the saved registers
    emitter.instruction("sub rsp, 32");                                         // two spill words
    emitter.instruction("and rsp, -16");                                        // call alignment from any parity
}

/// Restores the registers saved by [`save_x86_64`] and returns.
fn restore_x86_64(emitter: &mut Emitter) {
    emitter.instruction("mov rsp, rbp");                                        // drop the spill words
    for register in ["r11", "r10", "r9", "r8", "rdi", "rsi", "rdx", "rcx", "rax"] {
        emitter.instruction(&format!("pop {register}"));                        // restore a caller register
    }
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return with the caller state intact
}

/// Emits the x86_64 helpers.
fn emit_x86_64(emitter: &mut Emitter) {
    // -- record primitives: rdi = array or record --
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_link_records ---");
    // -- rdi = array, returns r9 = its record or null and r10 = its index slot --
    emitter.label_global("__rt_acl_find");
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_acl_find_miss");
    abi::emit_symbol_address(emitter, "r10", CURSOR_TABLE);
    emitter.instruction("sub r9, r10");                                         // slot offset shared by both side tables
    abi::emit_symbol_address(emitter, "r10", LINK_TABLE);
    emitter.instruction("add r10, r9");                                         // the array's index slot
    emitter.instruction("mov r9d, DWORD PTR [r10]");                            // heap offset of its record
    emitter.instruction("test r9, r9");                                         // is it linked?
    emitter.instruction("jz __rt_acl_find_done");                               // no
    abi::emit_symbol_address(emitter, "r11", "_heap_buf");
    emitter.instruction("add r9, r11");                                         // the record
    emitter.label("__rt_acl_find_done");
    emitter.instruction("ret");                                                 // report
    emitter.label("__rt_acl_find_miss");
    emitter.instruction("xor r9d, r9d");                                        // storage outside the heap is never linked
    emitter.instruction("ret");                                                 // report

    // -- rdi = array, returns r9 = a new indexed record, alone in its group --
    emitter.label_global("__rt_acl_new");
    emitter.instruction("sub rsp, 24");                                         // spill the array and record, aligned
    emitter.instruction("mov QWORD PTR [rsp], rdi");                            // array
    emitter.instruction("mov rax, 16");                                         // record payload
    emitter.instruction("call __rt_heap_alloc");                                // rax = record
    emitter.instruction("mov rdi, QWORD PTR [rsp]");                            // recover the array
    emitter.instruction("mov QWORD PTR [rax], rdi");                            // array
    emitter.instruction("mov QWORD PTR [rax + 8], rax");                        // a ring of one
    emitter.instruction("mov QWORD PTR [rsp + 8], rax");                        // keep the record
    emitter.instruction("call __rt_acl_find");                                  // r10 = the array's index slot
    emitter.instruction("mov r9, QWORD PTR [rsp + 8]");                         // recover the record
    abi::emit_symbol_address(emitter, "r11", "_heap_buf");
    emitter.instruction("mov rax, r9");                                         // copy it
    emitter.instruction("sub rax, r11");                                        // heap offset of the record
    emitter.instruction("mov DWORD PTR [r10], eax");                            // index it
    abi::emit_symbol_address(emitter, "r10", CURSOR_TABLE);
    emitter.instruction("add DWORD PTR [r10], 1");                              // one more record in use
    emitter.instruction("add rsp, 24");                                         // release the spills
    emitter.instruction("ret");                                                 // done

    // -- rdi = record: take it out of the index and free it --
    emitter.label_global("__rt_acl_drop");
    emitter.instruction("sub rsp, 8");                                          // spill the record and align
    emitter.instruction("mov QWORD PTR [rsp], rdi");                            // record
    emitter.instruction("mov rdi, QWORD PTR [rdi]");                            // its array
    emitter.instruction("call __rt_acl_find");                                  // r10 = the array's index slot
    emitter.instruction("mov DWORD PTR [r10], 0");                              // the array is no longer linked
    abi::emit_symbol_address(emitter, "r10", CURSOR_TABLE);
    emitter.instruction("sub DWORD PTR [r10], 1");                              // one record fewer in use
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // the record
    emitter.instruction("call __rt_heap_free");                                 // release it
    emitter.instruction("add rsp, 8");                                          // restore the stack
    emitter.instruction("ret");                                                 // done

    // -- rdi = source array, rsi = its separated copy --
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_link ---");
    emitter.label_global("__rt_array_cursor_link");
    save_x86_64(emitter);
    emitter.instruction("test rdi, rdi");                                       // nothing to carry
    emitter.instruction("jz __rt_array_cursor_link_done");                      // null source
    emitter.instruction("cmp rdi, rsi");                                        // the same storage was not separated
    emitter.instruction("je __rt_array_cursor_link_done");                      // nothing to carry
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_array_cursor_link_done");
    emitter.instruction("mov r11d, DWORD PTR [r9]");                            // source pointer
    emit_slot_x86_64(emitter, "rsi", "r9", "r10", "__rt_array_cursor_link_done");
    emitter.instruction("mov DWORD PTR [r9], r11d");                            // the copy keeps it exactly
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // element count
    emitter.instruction("cmp r11, r10");                                        // past the end?
    emitter.instruction("jb __rt_array_cursor_link_done");                      // a duplicate would keep it too
    emitter.instruction("test r10, r10");                                       // an empty array has one position
    emitter.instruction("jz __rt_array_cursor_link_done");                      // nothing to link
    emitter.instruction("mov QWORD PTR [rsp], rsi");                            // keep the copy
    emitter.instruction("call __rt_acl_find");                                  // is the source already linked?
    emitter.instruction("test r9, r9");                                         // found a record?
    emitter.instruction("jnz __rt_array_cursor_link_join");                     // join its group
    emitter.instruction("call __rt_acl_new");                                   // start a group
    emitter.label("__rt_array_cursor_link_join");
    emitter.instruction("mov QWORD PTR [rsp + 8], r9");                         // keep the source record
    emitter.instruction("mov rdi, QWORD PTR [rsp]");                            // copy
    emitter.instruction("call __rt_acl_new");                                   // its record
    emitter.instruction("mov r10, QWORD PTR [rsp + 8]");                        // source record
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");                       // rest of the ring
    emitter.instruction("mov QWORD PTR [r9 + 8], r11");                        // the copy precedes it
    emitter.instruction("mov QWORD PTR [r10 + 8], r9");                        // and follows the source
    emitter.label("__rt_array_cursor_link_done");
    restore_x86_64(emitter);

    // -- rax = array about to be written (rewinds) or freed (does not) --
    for (name, rewind) in [("__rt_array_cursor_leave", true), ("__rt_array_cursor_forget", false)] {
        emitter.blank();
        emitter.comment(&format!("--- runtime: {} ---", &name[5..]));
        emitter.label_global(name);
        emit_branch_if_cursor_links(emitter, "r11", &format!("{name}_linked"));
        emitter.instruction("ret");                                             // nothing is linked
        emitter.label(&format!("{name}_linked"));
        save_x86_64(emitter);
        emitter.instruction("mov rdi, rax");                                    // array
        emitter.instruction("call __rt_acl_find");                              // its record
        emitter.instruction("test r9, r9");                                     // linked?
        emitter.instruction(&format!("jz {name}_done"));                        // no
        emitter.instruction("mov QWORD PTR [rsp], r9");                         // keep the record
        if rewind {
            emitter.instruction("cmp QWORD PTR [r9 + 8], r9");                 // does another array remain?
            emitter.instruction(&format!("je {name}_unlink"));                  // no, PHP would not duplicate
            emitter.instruction("call __rt_array_cursor_rewind");               // PHP's duplicate starts over
            emitter.label(&format!("{name}_unlink"));
        }
        emitter.instruction("mov rdi, QWORD PTR [rsp]");                        // record
        emitter.instruction("mov r9, rdi");                                     // walk the ring to its predecessor
        emitter.label(&format!("{name}_prev"));
        emitter.instruction("cmp QWORD PTR [r9 + 8], rdi");                    // does it point back at the record?
        emitter.instruction(&format!("je {name}_splice"));                      // r9 precedes it
        emitter.instruction("mov r9, QWORD PTR [r9 + 8]");                     // advance
        emitter.instruction(&format!("jmp {name}_prev"));                       // keep walking
        emitter.label(&format!("{name}_splice"));
        emitter.instruction("mov r10, QWORD PTR [rdi + 8]");                   // successor in the ring
        emitter.instruction("mov QWORD PTR [r9 + 8], r10");                    // bypass the record
        emitter.instruction("mov QWORD PTR [rsp + 8], r9");                     // keep the predecessor
        emitter.instruction("call __rt_acl_drop");                              // release the record
        emitter.instruction("mov rdi, QWORD PTR [rsp + 8]");                    // predecessor
        emitter.instruction("cmp rdi, QWORD PTR [rsp]");                        // was the record alone?
        emitter.instruction(&format!("je {name}_done"));                        // nothing else to drop
        emitter.instruction("cmp QWORD PTR [rdi + 8], rdi");                   // is the predecessor alone now?
        emitter.instruction(&format!("jne {name}_done"));                       // others remain
        emitter.instruction("call __rt_acl_drop");                              // release it too
        emitter.label(&format!("{name}_done"));
        restore_x86_64(emitter);
    }

}
