//! Purpose:
//! Selects shared nullable-reference hash writes before copy-on-write consumes the caller's owner.
//!
//! Called from:
//! - The framed entry of both target variants of `__rt_hash_set`.
//!
//! Key details:
//! - Ordinary unique hashes avoid an extra lookup.
//! - A typed property's shared cell converts or refuses the value before COW or growth moves the
//!   table, so a refusal never strands the caller with the table it had before.
//! - `__rt_hash_set_constrain` runs the same check alone, for a caller that gives up its own hold
//!   on the table before the write.
//! - Shape12 writes leave the marker and hash unchanged, so their existing writer can run before COW.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, sentinels::NULL_SENTINEL};
use crate::codegen_support::callable_invoker_args::{INVOKER_ARG_REF_CELL_TAG, INVOKER_ARG_TAGGED_SCALAR_SOURCE};
use super::hash_layout::PINS_OFFSET;

/// Routes a shared hash's shape12 marker to its validating writer before cloning any storage.
pub(super) fn emit_shared_tagged_reference_selection(emitter: &mut Emitter) {
    let done = "__rt_hash_set_reference_layout_selected";
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz x0, {done}"));                    // a missing table cannot contain an existing reference marker
            abi::emit_load_int_immediate(emitter, "x9", NULL_SENTINEL);
            emitter.instruction("cmp x0, x9");                                  // a sentinel table has no heap header to inspect
            emitter.instruction(&format!("b.eq {done}"));                       // preserve the existing null-container normalization path
            emitter.instruction("ldr w9, [x0, #-12]");                          // count logical PHP owners before COW can consume this one
            emitter.instruction(&format!("ldr x10, [x0, #{PINS_OFFSET}]"));     // lifetime pins do not require copy-on-write separation
            emitter.instruction("sub x9, x9, x10");                             // use the same logical owner count as hash_ensure_unique
            emitter.instruction("cmp x9, #1");                                  // a unique hash keeps its header even if its entries grow
            emitter.instruction(&format!("b.ls {done}"));                       // unique ordinary writes need no preliminary hash lookup
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction(&format!("cbz x4, {done}"));                    // an absent key cannot write through a marker
            emitter.instruction("ldr x9, [x4, #40]");                           // inspect the original entry rather than its dereferenced value
            emitter.instruction("cmp x9, #7");                                  // invoker markers inhabit boxed Mixed hash entries
            emitter.instruction(&format!("b.ne {done}"));                       // preserve ordinary value and managed-reference updates
            emitter.instruction("ldr x14, [x4, #24]");                          // keep the marker box in the existing tagged writer's input register
            emitter.instruction(&format!("cbz x14, {done}"));                   // empty Mixed slots do not expose caller storage
            emitter.instruction("ldr x9, [x14]");                               // inspect the private descriptor marker tag
            emitter.instruction(&format!("cmp x9, #{INVOKER_ARG_REF_CELL_TAG}")); // ordinary boxes do not alias a caller slot
            emitter.instruction(&format!("b.ne {done}"));                       // leave their ownership with the ordinary setter
            emitter.instruction("ldr x9, [x14, #16]");                          // inspect the physical representation of the aliased slot
            emitter.instruction(&format!("cmp x9, #{INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // only inline nullable integers use the new refusal path
            emitter.instruction("b.eq __rt_hash_set_invoker_reference_tagged"); // validate and write the cell before any hash-owner transfer
            emitter.label(done);
            emitter.instruction("ldr x0, [sp]");                                // restore the original table for normal COW and null normalization
            emitter.instruction("ldr x9, [sp, #56]");                           // restore the selected-payload mode after lookup scratch use
        }
        Arch::X86_64 => {
            emitter.instruction("test rdi, rdi");                               // a missing table cannot contain an existing reference marker
            emitter.instruction(&format!("jz {done}"));                         // preserve null-table allocation without probing metadata
            abi::emit_load_int_immediate(emitter, "r11", NULL_SENTINEL);
            emitter.instruction("cmp rdi, r11");                                // a sentinel table has no heap header to inspect
            emitter.instruction(&format!("je {done}"));                         // preserve the existing null-container normalization path
            emitter.instruction("mov r10d, DWORD PTR [rdi - 12]");              // count logical PHP owners before COW can consume this one
            emitter.instruction(&format!("sub r10, QWORD PTR [rdi + {PINS_OFFSET}]")); // lifetime pins do not require copy-on-write separation
            emitter.instruction("cmp r10, 1");                                  // a unique hash keeps its header even if its entries grow
            emitter.instruction(&format!("jbe {done}"));                        // unique ordinary writes need no preliminary hash lookup
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction("test r8, r8");                                 // an absent key cannot write through a marker
            emitter.instruction(&format!("jz {done}"));                         // preserve ordinary insertion into the hash
            emitter.instruction("cmp QWORD PTR [r8 + 40], 7");                  // inspect the original entry rather than its dereferenced value
            emitter.instruction(&format!("jne {done}"));                        // preserve ordinary value and managed-reference updates
            emitter.instruction("mov r14, QWORD PTR [r8 + 24]");                // keep the marker box in the existing tagged writer's input register
            emitter.instruction("test r14, r14");                               // empty Mixed slots do not expose caller storage
            emitter.instruction(&format!("jz {done}"));                         // leave their ownership with the ordinary setter
            emitter.instruction(&format!("cmp QWORD PTR [r14], {INVOKER_ARG_REF_CELL_TAG}")); // ordinary boxes do not alias a caller slot
            emitter.instruction(&format!("jne {done}"));                        // only a descriptor marker can select its caller storage
            emitter.instruction(&format!("cmp QWORD PTR [r14 + 16], {INVOKER_ARG_TAGGED_SCALAR_SOURCE}")); // recognize inline nullable-integer storage
            emitter.instruction("je __rt_hash_set_invoker_reference_tagged_x"); // validate and write the cell before any hash-owner transfer
            emitter.label(done);
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // restore the original table for normal COW and null normalization
            emitter.instruction("mov r10, QWORD PTR [rbp - 64]");               // restore the selected-payload mode after lookup scratch use
        }
    }
}

/// Converts or refuses a write through a managed reference entry while the caller's table is
/// still the one it holds: a `TypeError` raised after a copy-on-write split or a growth would
/// leave the caller owning a table the runtime had already given away.
///
/// Only a write about to move the table looks the key up. The converted box replaces the saved
/// value, so the ordinary write-through accepts it a second time without changing it.
pub(super) fn emit_constrained_reference_precheck(emitter: &mut Emitter) {
    let check = "__rt_hash_set_precheck_lookup";
    let restore = "__rt_hash_set_precheck_restore";
    let done = "__rt_hash_set_precheck_done";
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- does this write split a shared table or grow it? --
            abi::emit_load_int_immediate(emitter, "x9", NULL_SENTINEL);
            emitter.instruction("cmp x0, x9");                                  // a sentinel table has no header and no entries
            emitter.instruction(&format!("b.eq {done}"));                       // leave null normalization to the ordinary path
            emitter.instruction("ldr w9, [x0, #-12]");                          // count owners the way hash_ensure_unique does
            emitter.instruction(&format!("ldr x10, [x0, #{PINS_OFFSET}]"));     // lifetime pins do not require separation
            emitter.instruction("sub x9, x9, x10");                             // logical owner count
            emitter.instruction("cmp x9, #1");                                  // a shared table will be split
            emitter.instruction(&format!("b.hi {check}"));                      // look the key up before the split
            emitter.instruction("ldr x9, [x0]");                                // live entry count
            emitter.instruction("ldr x10, [x0, #8]");                           // capacity
            emitter.instruction("lsl x9, x9, #2");                              // count * 4
            emitter.instruction("add x10, x10, x10, lsl #1");                   // capacity * 3
            emitter.instruction("cmp x9, x10");                                 // will the table grow?
            emitter.instruction(&format!("b.lt {done}"));                       // the table stays where the caller holds it
            emitter.label(check);
            emitter.instruction("ldr x1, [sp, #8]");                            // incoming key pointer
            emitter.instruction("ldr x2, [sp, #16]");                           // incoming key length
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction(&format!("cbz x4, {restore}"));                 // an absent key writes no reference
            emitter.instruction("ldr x9, [x4, #40]");                           // the entry's own tag
            emitter.instruction("cmp x9, #11");                                 // managed PHP reference entry
            emitter.instruction(&format!("b.ne {restore}"));                    // ordinary entries take any value
            emitter.instruction("ldr x9, [x4, #24]");                           // the reference cell, shared with any copy of the table
            emitter.instruction("str x9, [sp, #48]");                           // keep it in the not yet used probe slot
            emitter.instruction("ldr x9, [sp, #40]");                           // replacement value tag
            emitter.instruction("cmp x9, #7");                                  // already an owned box?
            emitter.instruction(&format!("b.eq {check}_boxed"));                // use it as it is
            emitter.instruction("mov x0, x9");                                  // tag for the owned-box helper
            emitter.instruction("ldr x1, [sp, #24]");                           // low payload word
            emitter.instruction("ldr x2, [sp, #32]");                           // high payload word
            emitter.instruction("bl __rt_hash_to_mixed_box_owned");             // box without adding a retain
            emitter.instruction("str x0, [sp, #24]");                           // the box is now the value to write
            emitter.instruction("mov x9, #7");                                  // boxed Mixed tag
            emitter.instruction("str x9, [sp, #40]");                           // record the new representation
            emitter.instruction("str xzr, [sp, #32]");                          // a box has no high word
            emitter.label(&format!("{check}_boxed"));
            emitter.instruction("ldr x0, [sp, #48]");                           // the reference cell
            emitter.instruction("ldr x1, [sp, #24]");                           // the boxed replacement
            emitter.instruction("bl __rt_reference_constraint_store");          // convert it, or throw with the table untouched
            emitter.instruction("str x0, [sp, #24]");                           // keep the converted box
            emitter.label(restore);
            emitter.instruction("ldr x0, [sp, #0]");                            // restore the table for the ordinary write
            emitter.label(done);
            emitter.instruction("ldr x9, [sp, #56]");                           // restore the selected-payload mode on every path
        }
        Arch::X86_64 => {
            // -- does this write split a shared table or grow it? --
            abi::emit_load_int_immediate(emitter, "r11", NULL_SENTINEL);
            emitter.instruction("cmp rdi, r11");                                // a sentinel table has no header and no entries
            emitter.instruction(&format!("je {done}"));                         // leave null normalization to the ordinary path
            emitter.instruction("mov eax, DWORD PTR [rdi - 12]");               // count owners the way hash_ensure_unique does
            emitter.instruction(&format!("sub rax, QWORD PTR [rdi + {PINS_OFFSET}]")); // lifetime pins do not require separation
            emitter.instruction("cmp rax, 1");                                  // a shared table will be split
            emitter.instruction(&format!("ja {check}"));                        // look the key up before the split
            emitter.instruction("mov rax, QWORD PTR [rdi]");                    // live entry count
            emitter.instruction("shl rax, 2");                                  // count * 4
            emitter.instruction("mov r11, QWORD PTR [rdi + 8]");                // capacity
            emitter.instruction("lea r11, [r11 + r11 * 2]");                    // capacity * 3
            emitter.instruction("cmp rax, r11");                                // will the table grow?
            emitter.instruction(&format!("jl {done}"));                         // the table stays where the caller holds it
            emitter.label(check);
            emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");               // incoming key pointer
            emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");               // incoming key length
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction("test r8, r8");                                 // an absent key writes no reference
            emitter.instruction(&format!("jz {restore}"));                      // continue with the ordinary insert
            emitter.instruction("cmp QWORD PTR [r8 + 40], 11");                 // managed PHP reference entry
            emitter.instruction(&format!("jne {restore}"));                     // ordinary entries take any value
            emitter.instruction("mov rax, QWORD PTR [r8 + 24]");                // the reference cell, shared with any copy of the table
            emitter.instruction("mov QWORD PTR [rbp - 56], rax");               // keep it in the not yet used probe slot
            emitter.instruction("cmp QWORD PTR [rbp - 48], 7");                 // already an owned box?
            emitter.instruction(&format!("je {check}_boxed"));                  // use it as it is
            emitter.instruction("mov rax, QWORD PTR [rbp - 48]");               // tag for the owned-box helper
            emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");               // low payload word
            emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");               // high payload word
            emitter.instruction("call __rt_hash_to_mixed_x86_box_owned");       // box without adding a retain
            emitter.instruction("mov QWORD PTR [rbp - 32], rax");               // the box is now the value to write
            emitter.instruction("mov QWORD PTR [rbp - 48], 7");                 // record the new representation
            emitter.instruction("mov QWORD PTR [rbp - 40], 0");                 // a box has no high word
            emitter.label(&format!("{check}_boxed"));
            emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");               // the reference cell
            emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");               // the boxed replacement
            emitter.instruction("call __rt_reference_constraint_store");        // convert it, or throw with the table untouched
            emitter.instruction("mov QWORD PTR [rbp - 32], rax");               // keep the converted box
            emitter.label(restore);
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // restore the table for the ordinary write
            emitter.instruction("mov r10, QWORD PTR [rbp - 64]");               // restore the selected-payload mode
            emitter.label(done);
        }
    }
}

/// Emits `__rt_hash_set_constrain`: converts or refuses the value of a `__rt_hash_set` call whose
/// key names a managed reference entry, without touching the table.
///
/// Takes and returns the `__rt_hash_set` argument registers; a converted value comes back as an
/// owned box. A caller uses it before releasing the box its table came from.
pub(super) fn emit_hash_set_constrain(emitter: &mut Emitter) {
    let done = "__rt_hash_set_constrain_done";
    let boxed = "__rt_hash_set_constrain_boxed";
    emitter.blank();
    emitter.label_global("__rt_hash_set_constrain");
    match emitter.target.arch {
        Arch::AArch64 => {
            // -- save the write's arguments and look the key up --
            emitter.instruction("sub sp, sp, #80");                             // argument snapshot and frame record
            emitter.instruction("stp x29, x30, [sp, #64]");                     // preserve the caller's frame
            emitter.instruction("add x29, sp, #64");                            // establish the helper frame
            emitter.instruction("stp x0, x1, [sp, #0]");                        // table and key low word
            emitter.instruction("stp x2, x3, [sp, #16]");                       // key high word and value low word
            emitter.instruction("stp x4, x5, [sp, #32]");                       // value high word and value tag
            abi::emit_load_int_immediate(emitter, "x9", NULL_SENTINEL);
            emitter.instruction("cmp x0, x9");                                  // a sentinel table has no entries
            emitter.instruction(&format!("b.eq {done}"));                       // nothing constrains the write
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction(&format!("cbz x4, {done}"));                    // an absent key writes no reference
            emitter.instruction("ldr x9, [x4, #40]");                           // the entry's own tag
            emitter.instruction("cmp x9, #11");                                 // managed PHP reference entry
            emitter.instruction(&format!("b.ne {done}"));                       // ordinary entries take any value
            emitter.instruction("ldr x9, [x4, #24]");                           // the reference cell
            emitter.instruction("str x9, [sp, #48]");                           // keep it across boxing
            // -- run the cell's constraint on an owned box of the value --
            emitter.instruction("ldr x9, [sp, #40]");                           // replacement value tag
            emitter.instruction("cmp x9, #7");                                  // already an owned box?
            emitter.instruction(&format!("b.eq {boxed}"));                      // use it as it is
            emitter.instruction("mov x0, x9");                                  // tag for the owned-box helper
            emitter.instruction("ldr x1, [sp, #24]");                           // low payload word
            emitter.instruction("ldr x2, [sp, #32]");                           // high payload word
            emitter.instruction("bl __rt_hash_to_mixed_box_owned");             // box without adding a retain
            emitter.instruction("str x0, [sp, #24]");                           // the box is now the value to write
            emitter.instruction("mov x9, #7");                                  // boxed Mixed tag
            emitter.instruction("str x9, [sp, #40]");                           // record the new representation
            emitter.instruction("str xzr, [sp, #32]");                          // a box has no high word
            emitter.label(boxed);
            emitter.instruction("ldr x0, [sp, #48]");                           // the reference cell
            emitter.instruction("ldr x1, [sp, #24]");                           // the boxed replacement
            emitter.instruction("bl __rt_reference_constraint_store");          // convert it, or throw
            emitter.instruction("str x0, [sp, #24]");                           // keep the converted box
            // -- return the write's arguments --
            emitter.label(done);
            emitter.instruction("ldp x0, x1, [sp, #0]");                        // table and key low word
            emitter.instruction("ldp x2, x3, [sp, #16]");                       // key high word and value low word
            emitter.instruction("ldp x4, x5, [sp, #32]");                       // value high word and value tag
            emitter.instruction("ldp x29, x30, [sp, #64]");                     // restore the caller's frame
            emitter.instruction("add sp, sp, #80");                             // release the snapshot
            emitter.instruction("ret");                                         // the caller performs the write
        }
        Arch::X86_64 => {
            // -- save the write's arguments and look the key up --
            emitter.instruction("push rbp");                                    // preserve the caller's frame
            emitter.instruction("mov rbp, rsp");                                // establish the helper frame
            emitter.instruction("sub rsp, 64");                                 // argument snapshot and the cell
            emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                // table
            emitter.instruction("mov QWORD PTR [rbp - 16], rsi");               // key low word
            emitter.instruction("mov QWORD PTR [rbp - 24], rdx");               // key high word
            emitter.instruction("mov QWORD PTR [rbp - 32], rcx");               // value low word
            emitter.instruction("mov QWORD PTR [rbp - 40], r8");                // value high word
            emitter.instruction("mov QWORD PTR [rbp - 48], r9");                // value tag
            abi::emit_load_int_immediate(emitter, "r11", NULL_SENTINEL);
            emitter.instruction("cmp rdi, r11");                                // a sentinel table has no entries
            emitter.instruction(&format!("je {done}"));                         // nothing constrains the write
            abi::emit_call_label(emitter, "__rt_hash_get");
            emitter.instruction("test r8, r8");                                 // an absent key writes no reference
            emitter.instruction(&format!("jz {done}"));                         // continue with the write
            emitter.instruction("cmp QWORD PTR [r8 + 40], 11");                 // managed PHP reference entry
            emitter.instruction(&format!("jne {done}"));                        // ordinary entries take any value
            emitter.instruction("mov rax, QWORD PTR [r8 + 24]");                // the reference cell
            emitter.instruction("mov QWORD PTR [rbp - 56], rax");               // keep it across boxing
            // -- run the cell's constraint on an owned box of the value --
            emitter.instruction("cmp QWORD PTR [rbp - 48], 7");                 // already an owned box?
            emitter.instruction(&format!("je {boxed}"));                        // use it as it is
            emitter.instruction("mov rax, QWORD PTR [rbp - 48]");               // tag for the owned-box helper
            emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");               // low payload word
            emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");               // high payload word
            emitter.instruction("call __rt_hash_to_mixed_x86_box_owned");       // box without adding a retain
            emitter.instruction("mov QWORD PTR [rbp - 32], rax");               // the box is now the value to write
            emitter.instruction("mov QWORD PTR [rbp - 48], 7");                 // record the new representation
            emitter.instruction("mov QWORD PTR [rbp - 40], 0");                 // a box has no high word
            emitter.label(boxed);
            emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");               // the reference cell
            emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");               // the boxed replacement
            emitter.instruction("call __rt_reference_constraint_store");        // convert it, or throw
            emitter.instruction("mov QWORD PTR [rbp - 32], rax");               // keep the converted box
            // -- return the write's arguments --
            emitter.label(done);
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // table
            emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");               // key low word
            emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");               // key high word
            emitter.instruction("mov rcx, QWORD PTR [rbp - 32]");               // value low word
            emitter.instruction("mov r8, QWORD PTR [rbp - 40]");                // value high word
            emitter.instruction("mov r9, QWORD PTR [rbp - 48]");                // value tag
            emitter.instruction("leave");                                       // release the snapshot
            emitter.instruction("ret");                                         // the caller performs the write
        }
    }
}
