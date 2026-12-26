//! Purpose:
//! Follows the part of PHP's hashtable layout that the internal pointer can observe:
//! the capacity and the positions that removals leave empty until the next resize.
//!
//! Called from:
//! - `__rt_array_cursor_unset`, fresh hash insertions, the hash rebuild and the clone
//!   emitters.
//!
//! Key details:
//! - Nothing is followed until a hash loses an element. The tracking word lives in the
//!   second `_array_cursor_index` granule of the hash header: the capacity, with the
//!   top bit set while PHP would still store the array as a list.
//! - Entries of other hashes keep their PHP position in their own side-table slot; a
//!   list's positions are its keys.
//! - When PHP's table is full it drops the empty positions, and a pointer past the end
//!   keeps its old position, so it lands that many elements later.
//! - `__rt_hash_new` clears the tracking word, so a reused header starts untracked.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::arrays::hash_layout;

use super::array_cursor::{emit_slot_aarch64, emit_slot_x86_64};

/// Emits the position-tracking helpers for the active target.
pub(super) fn emit_cursor_positions(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_renumber_aarch64(emitter);
            emit_track_aarch64(emitter);
            emit_insert_aarch64(emitter);
            emit_carry_aarch64(emitter);
            emit_dup_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_renumber_x86_64(emitter);
            emit_track_x86_64(emitter);
            emit_insert_x86_64(emitter);
            emit_carry_x86_64(emitter);
            emit_dup_x86_64(emitter);
        }
    }
}

/// `__rt_hash_cursor_renumber`: x0 = hash. Clobbers x10 and x12-x15.
fn emit_renumber_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    // -- give the entries the consecutive positions PHP has after a rebuild --
    emitter.label_global("__rt_hash_cursor_renumber");
    emitter.instruction("ldr x14, [x0, #24]");                                  // first slot in insertion order
    emitter.instruction("mov w15, #0");                                         // its position
    emitter.label("__rt_hcur_renum_loop");
    emitter.instruction("cmn x14, #1");                                         // passed the tail?
    emitter.instruction("b.eq __rt_hcur_renum_done");                           // every entry has its position
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x14");
    emit_slot_aarch64(emitter, "x10", "x12", "x13", "__rt_hcur_renum_done");
    emitter.instruction("str w15, [x12]");                                      // record the position in the entry's side slot
    emitter.instruction("ldr x14, [x10, #56]");                                 // next slot in insertion order
    emitter.instruction("add w15, w15, #1");                                    // next position
    emitter.instruction("b __rt_hcur_renum_loop");                              // continue
    emitter.label("__rt_hcur_renum_done");
    emitter.instruction("ret");                                                 // positions are consecutive
}

/// `__rt_hash_cursor_track`: x0 = hash. Clobbers x9-x15.
fn emit_track_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    // -- start following PHP's capacity and positions before the first removal --
    emitter.label_global("__rt_hash_cursor_track");
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_hcur_track_done");
    emitter.instruction("add x9, x9, #4");                                      // the header's second granule holds the tracking word
    emitter.instruction("ldr w11, [x9]");                                       // tracking word
    emitter.instruction("cbnz w11, __rt_hcur_track_done");                      // already followed
    emitter.instruction("ldr x12, [x0]");                                       // element count, before the removal
    emitter.instruction("mov x11, #8");                                         // PHP's smallest capacity
    emitter.label("__rt_hcur_track_size");
    emitter.instruction("cmp x11, x12");                                        // large enough for every element?
    emitter.instruction("b.hs __rt_hcur_track_classify");                       // yes
    emitter.instruction("lsl x11, x11, #1");                                    // next power of two
    emitter.instruction("b __rt_hcur_track_size");                              // keep doubling
    emitter.label("__rt_hcur_track_classify");
    emitter.instruction("ldr x13, [x0, #24]");                                  // first slot in insertion order
    emitter.instruction("mov x14, #-1");                                        // no previous key yet
    emitter.label("__rt_hcur_track_keys");
    emitter.instruction("cmn x13, #1");                                         // passed the tail?
    emitter.instruction("b.eq __rt_hcur_track_list");                           // ascending integer keys only
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x13");
    emitter.instruction("ldr x12, [x10, #16]");                                 // key length
    emitter.instruction("cmn x12, #1");                                         // integer key?
    emitter.instruction("b.ne __rt_hcur_track_mixed");                          // a string key makes PHP use a hash
    emitter.instruction("ldr x12, [x10, #8]");                                  // integer key
    emitter.instruction("cmp x12, x14");                                        // still ascending?
    emitter.instruction("b.le __rt_hcur_track_mixed");                          // an out of order key makes PHP use a hash
    emitter.instruction("mov x14, x12");                                        // previous key
    emitter.instruction("ldr x13, [x10, #56]");                                 // next slot
    emitter.instruction("b __rt_hcur_track_keys");                              // continue
    emitter.label("__rt_hcur_track_list");
    emitter.instruction("cmp x14, x11, lsl #1");                                // are the keys too sparse for a PHP list?
    emitter.instruction("b.ge __rt_hcur_track_mixed");                          // then PHP uses a hash
    emitter.instruction("orr w11, w11, #0x80000000");                           // a list never compacts
    emitter.instruction("str w11, [x9]");                                       // publish the tracking word
    emitter.instruction("ret");                                                 // a list keeps its positions in its keys
    emitter.label("__rt_hcur_track_mixed");
    emitter.instruction("str w11, [x9]");                                       // publish the capacity
    emitter.instruction("str x30, [sp, #-16]!");                                // preserve the return address
    emitter.instruction("bl __rt_hash_cursor_renumber");                        // number the entries
    emitter.instruction("ldr x30, [sp], #16");                                  // restore the return address
    emitter.label("__rt_hcur_track_done");
    emitter.instruction("ret");                                                 // tracking is in place
}

/// `__rt_hash_cursor_insert`: preserves every register but the flags.
fn emit_insert_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    // -- follow one new entry: x0 = hash, x1 = the entry just linked at the tail --
    emitter.label_global("__rt_hash_cursor_insert");
    emitter.instruction("sub sp, sp, #80");                                     // reserve the scratch save area
    emitter.instruction("stp x9, x10, [sp]");                                   // preserve the first scratch pair
    emitter.instruction("stp x11, x12, [sp, #16]");                             // preserve the second scratch pair
    emitter.instruction("stp x13, x14, [sp, #32]");                             // preserve the third scratch pair
    emitter.instruction("stp x15, x30, [sp, #48]");                             // preserve the last scratch register and the return address
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_hcur_insert_done");
    emitter.instruction("add x9, x9, #4");                                      // tracking word of this hash
    emitter.instruction("ldr w11, [x9]");                                       // capacity and list flag
    emitter.instruction("cbz w11, __rt_hcur_insert_done");                      // nothing was ever removed
    emitter.instruction("ldr x12, [x0]");                                       // element count, including the new entry
    emitter.instruction("ldr x13, [x1, #48]");                                  // previous tail slot
    emitter.instruction("tbnz w11, #31, __rt_hcur_insert_list");                // lists follow their keys
    emitter.instruction("mov w14, #0");                                         // an empty table starts at position zero
    emitter.instruction("cmn x13, #1");                                         // was there a previous tail?
    emitter.instruction("b.eq __rt_hcur_insert_place");                         // no
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x13");
    emit_slot_aarch64(emitter, "x10", "x14", "x15", "__rt_hcur_insert_done");
    emitter.instruction("ldr w14, [x14]");                                      // position of the previous tail
    emitter.instruction("add w14, w14, #1");                                    // the position PHP gives the new entry
    emitter.label("__rt_hcur_insert_place");
    emitter.instruction("cmp w14, w11");                                        // is PHP's table full?
    emitter.instruction("b.hs __rt_hcur_insert_full");                          // it resizes and drops the holes
    emit_slot_aarch64(emitter, "x1", "x10", "x15", "__rt_hcur_insert_done");
    emitter.instruction("str w14, [x10]");                                      // record the new position
    emitter.instruction("b __rt_hcur_insert_done");                             // nothing else moves
    emitter.label("__rt_hcur_insert_full");
    emitter.instruction("sub x12, x12, #1");                                    // element count before this insert
    emitter.instruction("sub x14, x14, x12");                                   // holes in PHP's table
    emitter.instruction("ldr w15, [x9, #-4]");                                  // internal pointer
    emitter.instruction("cmp x15, x12");                                        // was it past the end?
    emitter.instruction("b.lo __rt_hcur_insert_grow");                          // a pointer on an element follows it
    emitter.instruction("add w15, w15, w14");                                   // past the end it keeps its position, so the holes count
    emitter.instruction("str w15, [x9, #-4]");                                  // publish the pointer
    emitter.label("__rt_hcur_insert_grow");
    emitter.instruction("lsr x15, x12, #5");                                    // PHP compacts in place above this many holes
    emitter.instruction("cmp x14, x15");                                        // enough holes?
    emitter.instruction("b.hi __rt_hcur_insert_store");                         // keep the capacity
    emitter.instruction("lsl w11, w11, #1");                                    // otherwise double it
    emitter.label("__rt_hcur_insert_store");
    emitter.instruction("str w11, [x9]");                                       // publish the capacity
    emitter.instruction("bl __rt_hash_cursor_renumber");                        // the rebuild left no holes
    emitter.instruction("b __rt_hcur_insert_done");                             // finished
    emitter.label("__rt_hcur_insert_list");
    emitter.instruction("and w11, w11, #0x7fffffff");                           // PHP capacity of the list
    emitter.instruction("mov x15, #-1");                                        // an empty list precedes every key
    emitter.instruction("cmn x13, #1");                                         // was there a previous tail?
    emitter.instruction("b.eq __rt_hcur_insert_key");                           // no
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x13");
    emitter.instruction("ldr x15, [x10, #8]");                                  // previous tail key
    emitter.label("__rt_hcur_insert_key");
    emitter.instruction("ldr x14, [x1, #16]");                                  // new key length
    emitter.instruction("cmn x14, #1");                                         // integer key?
    emitter.instruction("b.ne __rt_hcur_insert_convert");                       // a string key turns the list into a hash
    emitter.instruction("ldr x14, [x1, #8]");                                   // new integer key
    emitter.instruction("cmp x14, x15");                                        // appended after the last key?
    emitter.instruction("b.le __rt_hcur_insert_convert");                       // filling a hole turns the list into a hash
    emitter.instruction("cmp x14, x11, lsl #1");                                // too sparse for a list?
    emitter.instruction("b.ge __rt_hcur_insert_convert");                       // turns into a hash
    // -- PHP only grows a list for a new key while more than half of it is used --
    emitter.instruction("cmp x14, x11");                                        // does the key fit the capacity?
    emitter.instruction("b.lo __rt_hcur_insert_grown");                         // yes
    emitter.instruction("sub x10, x12, #1");                                    // element count before this insert
    emitter.instruction("cmp x10, x11, lsr #1");                                // more than half used?
    emitter.instruction("b.ls __rt_hcur_insert_convert");                       // otherwise PHP turns it into a hash
    emitter.label("__rt_hcur_insert_grown");
    // -- a pointer past the end can land in the gap a key jump leaves --
    emitter.instruction("ldr w10, [x9, #-4]");                                  // internal pointer
    emitter.instruction("sub x12, x12, #1");                                    // element count before this insert
    emitter.instruction("cmp x10, x12");                                        // was it past the end?
    emitter.instruction("b.lo __rt_hcur_insert_reserve");                       // a pointer on an element stays
    emitter.instruction("sub x10, x10, x12");                                   // how far past the end
    emitter.instruction("add x10, x10, x15");                                   // plus the last key
    emitter.instruction("add x10, x10, #1");                                    // the position PHP holds
    emitter.instruction("cmp x10, x14");                                        // against the new key
    emitter.instruction("b.gt __rt_hcur_insert_beyond");                        // still past the new element
    emitter.instruction("b.eq __rt_hcur_insert_on_new");                        // exactly on it
    emitter.instruction("add w13, w10, #1");                                    // the position sits in the gap
    emitter.instruction("str w13, [x9, #4]");                                   // remember it, biased by one
    emitter.label("__rt_hcur_insert_on_new");
    emitter.instruction("str w12, [x9, #-4]");                                  // the new element is current
    emitter.instruction("b __rt_hcur_insert_reserve");                          // continue
    emitter.label("__rt_hcur_insert_beyond");
    emitter.instruction("sub x10, x10, x14");                                   // positions left past the new element
    emitter.instruction("add x10, x10, x12");                                   // in ordinals
    emitter.instruction("str w10, [x9, #-4]");                                  // publish the pointer
    emitter.label("__rt_hcur_insert_reserve");
    emitter.instruction("cmp x14, x11");                                        // does the key fit?
    emitter.instruction("b.lo __rt_hcur_insert_fits");                          // yes
    emitter.instruction("lsl x11, x11, #1");                                    // lists only ever double
    emitter.instruction("b __rt_hcur_insert_reserve");                          // continue
    emitter.label("__rt_hcur_insert_fits");
    emitter.instruction("add x10, x14, #1");                                    // PHP lists follow the appended key, even downwards
    emitter.instruction(&format!("str x10, [x0, #{}]", hash_layout::NEXT_INDEX_OFFSET));// so a list emptied by removals numbers from here
    emitter.instruction("orr w11, w11, #0x80000000");                           // still a list
    emitter.instruction("str w11, [x9]");                                       // publish the capacity
    emitter.instruction("b __rt_hcur_insert_done");                             // finished
    emitter.label("__rt_hcur_insert_convert");
    emitter.instruction("add x14, x15, #1");                                    // slots the list used
    emitter.instruction("sub x12, x12, #1");                                    // element count before this insert
    emitter.instruction("ldr w15, [x9, #4]");                                   // a position remembered inside a gap
    emitter.instruction("cbz w15, __rt_hcur_insert_holes");                     // none
    emitter.instruction("sub w15, w15, #1");                                    // remove the bias
    emitter.instruction("str w15, [x9, #-4]");                                  // the compaction leaves that position alone
    emitter.instruction("str wzr, [x9, #4]");                                   // the gap is gone
    emitter.instruction("b __rt_hcur_insert_converted");                        // continue
    emitter.label("__rt_hcur_insert_holes");
    emitter.instruction("sub x14, x14, x12");                                   // holes the conversion drops
    emitter.instruction("ldr w15, [x9, #-4]");                                  // internal pointer
    emitter.instruction("cmp x15, x12");                                        // was it past the end?
    emitter.instruction("b.lo __rt_hcur_insert_converted");                     // a pointer on an element follows it
    emitter.instruction("add w15, w15, w14");                                   // past the end it keeps its position
    emitter.instruction("str w15, [x9, #-4]");                                  // publish the pointer
    emitter.label("__rt_hcur_insert_converted");
    emitter.instruction("cmp x12, x11");                                        // is there room for the new entry?
    emitter.instruction("b.lo __rt_hcur_insert_store");                         // yes
    emitter.instruction("lsl w11, w11, #1");                                    // no, the hash doubles
    emitter.instruction("b __rt_hcur_insert_store");                            // publish and number the entries
    emitter.label("__rt_hcur_insert_done");
    emitter.instruction("ldp x9, x10, [sp]");                                   // restore the first scratch pair
    emitter.instruction("ldp x11, x12, [sp, #16]");                             // restore the second scratch pair
    emitter.instruction("ldp x13, x14, [sp, #32]");                             // restore the third scratch pair
    emitter.instruction("ldp x15, x30, [sp, #48]");                             // restore the last scratch register and the return address
    emitter.instruction("add sp, sp, #80");                                     // release the save area
    emitter.instruction("ret");                                                 // return with every argument untouched
}

/// `__rt_hash_cursor_carry`: preserves every register but the flags.
fn emit_carry_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    // -- move the positions along when the entry storage is rebuilt: x0 = hash, x1 = rebuild --
    emitter.label_global("__rt_hash_cursor_carry");
    emitter.instruction("sub sp, sp, #80");                                     // reserve the scratch save area
    emitter.instruction("stp x9, x10, [sp]");                                   // preserve the first scratch pair
    emitter.instruction("stp x11, x12, [sp, #16]");                             // preserve the second scratch pair
    emitter.instruction("stp x13, x14, [sp, #32]");                             // preserve the third scratch pair
    emitter.instruction("stp x15, x30, [sp, #48]");                             // preserve the last scratch register and the return address
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_hcur_carry_done");
    emitter.instruction("ldr w11, [x9, #4]");                                   // tracking word
    emitter.instruction("cbz w11, __rt_hcur_carry_done");                       // untracked
    emitter.instruction("tbnz w11, #31, __rt_hcur_carry_done");                 // lists store no positions
    emitter.instruction("ldr x13, [x0, #24]");                                  // first old slot
    emitter.instruction("ldr x14, [x1, #24]");                                  // first new slot
    emitter.label("__rt_hcur_carry_loop");
    emitter.instruction("cmn x13, #1");                                         // passed the old tail?
    emitter.instruction("b.eq __rt_hcur_carry_done");                           // finished
    emitter.instruction("cmn x14, #1");                                         // passed the new tail?
    emitter.instruction("b.eq __rt_hcur_carry_done");                           // finished
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x13");
    emit_slot_aarch64(emitter, "x10", "x12", "x15", "__rt_hcur_carry_done");
    emitter.instruction("ldr w11, [x12]");                                      // old position
    hash_layout::emit_entry_address(emitter, "x9", "x1", "x14");
    emit_slot_aarch64(emitter, "x9", "x12", "x15", "__rt_hcur_carry_done");
    emitter.instruction("str w11, [x12]");                                      // same position in the new storage
    emitter.instruction("ldr x13, [x10, #56]");                                 // next old slot
    emitter.instruction("ldr x14, [x9, #56]");                                  // next new slot
    emitter.instruction("b __rt_hcur_carry_loop");                              // continue
    emitter.label("__rt_hcur_carry_done");
    emitter.instruction("ldp x9, x10, [sp]");                                   // restore the first scratch pair
    emitter.instruction("ldp x11, x12, [sp, #16]");                             // restore the second scratch pair
    emitter.instruction("ldp x13, x14, [sp, #32]");                             // restore the third scratch pair
    emitter.instruction("ldp x15, x30, [sp, #48]");                             // restore the last scratch register and the return address
    emitter.instruction("add sp, sp, #80");                                     // release the save area
    emitter.instruction("ret");                                                 // return with every argument untouched
}

/// `__rt_array_cursor_dup`: preserves every register but the flags.
fn emit_dup_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    // -- a PHP array duplication: x0 = source, x1 = its copy --
    emitter.label_global("__rt_array_cursor_dup");
    emitter.instruction("sub sp, sp, #80");                                     // reserve the scratch save area
    emitter.instruction("stp x9, x10, [sp]");                                   // preserve the first scratch pair
    emitter.instruction("stp x11, x12, [sp, #16]");                             // preserve the second scratch pair
    emitter.instruction("stp x13, x14, [sp, #32]");                             // preserve the third scratch pair
    emitter.instruction("stp x15, x30, [sp, #48]");                             // preserve the last scratch register and the return address
    emitter.instruction("mov w11, #0");                                         // a static source is rewound
    emitter.instruction("mov w13, #0");                                         // and untracked
    emitter.instruction("mov w15, #0");                                         // with no gap position
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_hcur_dup_write");
    emitter.instruction("ldr w11, [x9]");                                       // source pointer
    emitter.instruction("ldr x12, [x0]");                                       // element count
    emitter.instruction("cmp x11, x12");                                        // still on an element?
    emitter.instruction("csel w11, w11, wzr, lo");                              // PHP rewinds a copy whose pointer ran off the end
    emitter.instruction("ldr x14, [x0, #-8]");                                  // heap kind word
    emitter.instruction("and x14, x14, #0xff");                                 // isolate the kind
    emitter.instruction("cmp x14, #3");                                         // associative array?
    emitter.instruction("b.ne __rt_hcur_dup_write");                            // only hashes are tracked
    emitter.instruction("ldr w13, [x9, #4]");                                   // source tracking word
    emitter.instruction("ldr w15, [x9, #8]");                                   // source gap position
    emitter.label("__rt_hcur_dup_write");
    emit_slot_aarch64(emitter, "x1", "x9", "x10", "__rt_hcur_dup_done");
    emitter.instruction("str w11, [x9]");                                       // install the pointer on the copy
    emitter.instruction("ldr x14, [x1, #-8]");                                  // heap kind word of the copy
    emitter.instruction("and x14, x14, #0xff");                                 // isolate the kind
    emitter.instruction("cmp x14, #3");                                         // associative array?
    emitter.instruction("b.ne __rt_hcur_dup_done");                             // nothing else to carry
    emitter.instruction("str w13, [x9, #4]");                                   // the copy keeps the capacity
    emitter.instruction("str w15, [x9, #8]");                                   // and the gap position
    emitter.instruction("cbz w13, __rt_hcur_dup_done");                         // untracked
    emitter.instruction("tbnz w13, #31, __rt_hcur_dup_done");                   // a list copy keeps its keys
    emitter.instruction("str x0, [sp, #64]");                                   // preserve the source argument
    emitter.instruction("mov x0, x1");                                          // number the copy
    emitter.instruction("bl __rt_hash_cursor_renumber");                        // PHP's copy of a hash has no holes
    emitter.instruction("ldr x0, [sp, #64]");                                   // restore the source argument
    emitter.label("__rt_hcur_dup_done");
    emitter.instruction("ldp x9, x10, [sp]");                                   // restore the first scratch pair
    emitter.instruction("ldp x11, x12, [sp, #16]");                             // restore the second scratch pair
    emitter.instruction("ldp x13, x14, [sp, #32]");                             // restore the third scratch pair
    emitter.instruction("ldp x15, x30, [sp, #48]");                             // restore the last scratch register and the return address
    emitter.instruction("add sp, sp, #80");                                     // release the save area
    emitter.instruction("ret");                                                 // return with every argument untouched
}

/// `__rt_hash_cursor_renumber`: rdi = hash. Clobbers rax, rcx, r9, r10 and r11.
fn emit_renumber_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    // -- give the entries the consecutive positions PHP has after a rebuild --
    emitter.label_global("__rt_hash_cursor_renumber");
    emitter.instruction("mov rax, QWORD PTR [rdi + 24]");                       // first slot in insertion order
    emitter.instruction("xor ecx, ecx");                                        // its position
    emitter.label("__rt_hcur_renum_loop");
    emitter.instruction("cmp rax, -1");                                         // passed the tail?
    emitter.instruction("je __rt_hcur_renum_done");                             // every entry has its position
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rax");
    emit_slot_x86_64(emitter, "r10", "r9", "r11", "__rt_hcur_renum_done");
    emitter.instruction("mov DWORD PTR [r9], ecx");                             // record the position in the entry's side slot
    emitter.instruction("mov rax, QWORD PTR [r10 + 56]");                       // next slot in insertion order
    emitter.instruction("add ecx, 1");                                          // next position
    emitter.instruction("jmp __rt_hcur_renum_loop");                            // continue
    emitter.label("__rt_hcur_renum_done");
    emitter.instruction("ret");                                                 // positions are consecutive
}

/// `__rt_hash_cursor_track`: rdi = hash. Clobbers every scratch register but rdi and rsi.
fn emit_track_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    // -- start following PHP's capacity and positions before the first removal --
    emitter.label_global("__rt_hash_cursor_track");
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_hcur_track_done");
    emitter.instruction("add r9, 4");                                           // the header's second granule holds the tracking word
    emitter.instruction("cmp DWORD PTR [r9], 0");                               // already followed?
    emitter.instruction("jne __rt_hcur_track_done");                            // yes
    emitter.instruction("mov rdx, QWORD PTR [rdi]");                            // element count, before the removal
    emitter.instruction("mov ecx, 8");                                          // PHP's smallest capacity
    emitter.label("__rt_hcur_track_size");
    emitter.instruction("cmp rcx, rdx");                                        // large enough for every element?
    emitter.instruction("jae __rt_hcur_track_classify");                        // yes
    emitter.instruction("add rcx, rcx");                                        // next power of two
    emitter.instruction("jmp __rt_hcur_track_size");                            // keep doubling
    emitter.label("__rt_hcur_track_classify");
    emitter.instruction("mov rax, QWORD PTR [rdi + 24]");                       // first slot in insertion order
    emitter.instruction("mov r8, -1");                                          // no previous key yet
    emitter.label("__rt_hcur_track_keys");
    emitter.instruction("cmp rax, -1");                                         // passed the tail?
    emitter.instruction("je __rt_hcur_track_list");                             // ascending integer keys only
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rax");
    emitter.instruction("cmp QWORD PTR [r10 + 16], -1");                        // integer key?
    emitter.instruction("jne __rt_hcur_track_mixed");                           // a string key makes PHP use a hash
    emitter.instruction("mov r11, QWORD PTR [r10 + 8]");                        // integer key
    emitter.instruction("cmp r11, r8");                                         // still ascending?
    emitter.instruction("jle __rt_hcur_track_mixed");                           // an out of order key makes PHP use a hash
    emitter.instruction("mov r8, r11");                                         // previous key
    emitter.instruction("mov rax, QWORD PTR [r10 + 56]");                       // next slot
    emitter.instruction("jmp __rt_hcur_track_keys");                            // continue
    emitter.label("__rt_hcur_track_list");
    emitter.instruction("lea r10, [rcx + rcx]");                                // sparsity limit of a PHP list
    emitter.instruction("cmp r8, r10");                                         // too sparse?
    emitter.instruction("jge __rt_hcur_track_mixed");                           // then PHP uses a hash
    emitter.instruction("or ecx, 0x80000000");                                  // a list never compacts
    emitter.instruction("mov DWORD PTR [r9], ecx");                             // publish the tracking word
    emitter.instruction("ret");                                                 // a list keeps its positions in its keys
    emitter.label("__rt_hcur_track_mixed");
    emitter.instruction("mov DWORD PTR [r9], ecx");                             // publish the capacity
    emitter.instruction("jmp __rt_hash_cursor_renumber");                       // number the entries and return from there
    emitter.label("__rt_hcur_track_done");
    emitter.instruction("ret");                                                 // tracking is in place
}

/// `__rt_hash_cursor_insert`: preserves every general register.
fn emit_insert_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    // -- follow one new entry: rdi = hash, rsi = the entry just linked at the tail --
    emitter.label_global("__rt_hash_cursor_insert");
    emitter.instruction("push rax");                                            // preserve rax
    emitter.instruction("push rcx");                                            // preserve rcx
    emitter.instruction("push rdx");                                            // preserve rdx
    emitter.instruction("push r8");                                             // preserve r8
    emitter.instruction("push r9");                                             // preserve r9
    emitter.instruction("push r10");                                            // preserve r10
    emitter.instruction("push r11");                                            // preserve r11
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_hcur_insert_done");
    emitter.instruction("add r9, 4");                                           // tracking word of this hash
    emitter.instruction("mov ecx, DWORD PTR [r9]");                             // capacity and list flag
    emitter.instruction("test ecx, ecx");                                       // was anything ever removed?
    emitter.instruction("jz __rt_hcur_insert_done");                            // no
    emitter.instruction("mov rdx, QWORD PTR [rdi]");                            // element count, including the new entry
    emitter.instruction("mov rax, QWORD PTR [rsi + 48]");                       // previous tail slot
    emitter.instruction("js __rt_hcur_insert_list_entry");                      // lists follow their keys
    emitter.instruction("xor r8d, r8d");                                        // an empty table starts at position zero
    emitter.instruction("cmp rax, -1");                                         // was there a previous tail?
    emitter.instruction("je __rt_hcur_insert_place");                           // no
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rax");
    emit_slot_x86_64(emitter, "r10", "r11", "r8", "__rt_hcur_insert_done");
    emitter.instruction("mov r8d, DWORD PTR [r11]");                            // position of the previous tail
    emitter.instruction("add r8d, 1");                                          // the position PHP gives the new entry
    emitter.label("__rt_hcur_insert_place");
    emitter.instruction("cmp r8d, ecx");                                        // is PHP's table full?
    emitter.instruction("jae __rt_hcur_insert_full");                           // it resizes and drops the holes
    emit_slot_x86_64(emitter, "rsi", "r10", "r11", "__rt_hcur_insert_done");
    emitter.instruction("mov DWORD PTR [r10], r8d");                            // record the new position
    emitter.instruction("jmp __rt_hcur_insert_done");                           // nothing else moves
    emitter.label("__rt_hcur_insert_full");
    emitter.instruction("sub rdx, 1");                                          // element count before this insert
    emitter.instruction("mov r10, r8");                                         // slots PHP used
    emitter.instruction("sub r10, rdx");                                        // holes in PHP's table
    emitter.instruction("mov eax, DWORD PTR [r9 - 4]");                         // internal pointer
    emitter.instruction("cmp rax, rdx");                                        // was it past the end?
    emitter.instruction("jb __rt_hcur_insert_grow");                            // a pointer on an element follows it
    emitter.instruction("add eax, r10d");                                       // past the end it keeps its position, so the holes count
    emitter.instruction("mov DWORD PTR [r9 - 4], eax");                         // publish the pointer
    emitter.label("__rt_hcur_insert_grow");
    emitter.instruction("mov rax, rdx");                                        // element count
    emitter.instruction("shr rax, 5");                                          // PHP compacts in place above this many holes
    emitter.instruction("cmp r10, rax");                                        // enough holes?
    emitter.instruction("ja __rt_hcur_insert_store");                           // keep the capacity
    emitter.instruction("add ecx, ecx");                                        // otherwise double it
    emitter.label("__rt_hcur_insert_store");
    emitter.instruction("mov DWORD PTR [r9], ecx");                             // publish the capacity
    emitter.instruction("call __rt_hash_cursor_renumber");                      // the rebuild left no holes
    emitter.instruction("jmp __rt_hcur_insert_done");                           // finished
    emitter.label("__rt_hcur_insert_list_entry");
    emitter.instruction("and ecx, 0x7fffffff");                                 // PHP capacity of the list
    emitter.instruction("mov r8, -1");                                          // an empty list precedes every key
    emitter.instruction("cmp rax, -1");                                         // was there a previous tail?
    emitter.instruction("je __rt_hcur_insert_key");                             // no
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rax");
    emitter.instruction("mov r8, QWORD PTR [r10 + 8]");                         // previous tail key
    emitter.label("__rt_hcur_insert_key");
    emitter.instruction("cmp QWORD PTR [rsi + 16], -1");                        // integer key?
    emitter.instruction("jne __rt_hcur_insert_convert");                        // a string key turns the list into a hash
    emitter.instruction("mov r10, QWORD PTR [rsi + 8]");                        // new integer key
    emitter.instruction("cmp r10, r8");                                         // appended after the last key?
    emitter.instruction("jle __rt_hcur_insert_convert");                        // filling a hole turns the list into a hash
    emitter.instruction("lea r11, [rcx + rcx]");                                // sparsity limit of a PHP list
    emitter.instruction("cmp r10, r11");                                        // too sparse?
    emitter.instruction("jge __rt_hcur_insert_convert");                        // turns into a hash
    // -- PHP only grows a list for a new key while more than half of it is used --
    emitter.instruction("cmp r10, rcx");                                        // does the key fit the capacity?
    emitter.instruction("jl __rt_hcur_insert_grown");                           // yes
    emitter.instruction("mov rax, rdx");                                        // element count
    emitter.instruction("sub rax, 1");                                          // before this insert
    emitter.instruction("mov r11, rcx");                                        // capacity
    emitter.instruction("shr r11, 1");                                          // half of it
    emitter.instruction("cmp rax, r11");                                        // more than half used?
    emitter.instruction("jbe __rt_hcur_insert_convert");                        // otherwise PHP turns it into a hash
    emitter.label("__rt_hcur_insert_grown");
    // -- a pointer past the end can land in the gap a key jump leaves --
    emitter.instruction("mov eax, DWORD PTR [r9 - 4]");                         // internal pointer
    emitter.instruction("mov r11, rdx");                                        // element count
    emitter.instruction("sub r11, 1");                                          // before this insert
    emitter.instruction("cmp rax, r11");                                        // was it past the end?
    emitter.instruction("jb __rt_hcur_insert_reserve");                         // a pointer on an element stays
    emitter.instruction("sub rax, r11");                                        // how far past the end
    emitter.instruction("add rax, r8");                                         // plus the last key
    emitter.instruction("add rax, 1");                                          // the position PHP holds
    emitter.instruction("cmp rax, r10");                                        // against the new key
    emitter.instruction("jg __rt_hcur_insert_beyond");                          // still past the new element
    emitter.instruction("je __rt_hcur_insert_on_new");                          // exactly on it
    emitter.instruction("add eax, 1");                                          // the position sits in the gap
    emitter.instruction("mov DWORD PTR [r9 + 4], eax");                         // remember it, biased by one
    emitter.label("__rt_hcur_insert_on_new");
    emitter.instruction("mov DWORD PTR [r9 - 4], r11d");                        // the new element is current
    emitter.instruction("jmp __rt_hcur_insert_reserve");                        // continue
    emitter.label("__rt_hcur_insert_beyond");
    emitter.instruction("sub rax, r10");                                        // positions left past the new element
    emitter.instruction("add rax, r11");                                        // in ordinals
    emitter.instruction("mov DWORD PTR [r9 - 4], eax");                         // publish the pointer
    emitter.label("__rt_hcur_insert_reserve");
    emitter.instruction("cmp r10, rcx");                                        // does the key fit?
    emitter.instruction("jb __rt_hcur_insert_fits");                            // yes
    emitter.instruction("add rcx, rcx");                                        // lists only ever double
    emitter.instruction("jmp __rt_hcur_insert_reserve");                        // continue
    emitter.label("__rt_hcur_insert_fits");
    emitter.instruction("lea rax, [r10 + 1]");                                  // PHP lists follow the appended key, even downwards
    emitter.instruction(&format!("mov QWORD PTR [rdi + {}], rax", hash_layout::NEXT_INDEX_OFFSET));// so a list emptied by removals numbers from here
    emitter.instruction("or ecx, 0x80000000");                                  // still a list
    emitter.instruction("mov DWORD PTR [r9], ecx");                             // publish the capacity
    emitter.instruction("jmp __rt_hcur_insert_done");                           // finished
    emitter.label("__rt_hcur_insert_convert");
    emitter.instruction("add r8, 1");                                           // slots the list used
    emitter.instruction("sub rdx, 1");                                          // element count before this insert
    emitter.instruction("mov eax, DWORD PTR [r9 + 4]");                         // a position remembered inside a gap
    emitter.instruction("test eax, eax");                                       // is there one?
    emitter.instruction("jz __rt_hcur_insert_holes");                           // none
    emitter.instruction("sub eax, 1");                                          // remove the bias
    emitter.instruction("mov DWORD PTR [r9 - 4], eax");                         // the compaction leaves that position alone
    emitter.instruction("mov DWORD PTR [r9 + 4], 0");                           // the gap is gone
    emitter.instruction("jmp __rt_hcur_insert_converted");                      // continue
    emitter.label("__rt_hcur_insert_holes");
    emitter.instruction("sub r8, rdx");                                         // holes the conversion drops
    emitter.instruction("mov eax, DWORD PTR [r9 - 4]");                         // internal pointer
    emitter.instruction("cmp rax, rdx");                                        // was it past the end?
    emitter.instruction("jb __rt_hcur_insert_converted");                       // a pointer on an element follows it
    emitter.instruction("add eax, r8d");                                        // past the end it keeps its position
    emitter.instruction("mov DWORD PTR [r9 - 4], eax");                         // publish the pointer
    emitter.label("__rt_hcur_insert_converted");
    emitter.instruction("cmp rdx, rcx");                                        // is there room for the new entry?
    emitter.instruction("jb __rt_hcur_insert_store");                           // yes
    emitter.instruction("add ecx, ecx");                                        // no, the hash doubles
    emitter.instruction("jmp __rt_hcur_insert_store");                          // publish and number the entries
    emitter.label("__rt_hcur_insert_done");
    emitter.instruction("pop r11");                                             // restore r11
    emitter.instruction("pop r10");                                             // restore r10
    emitter.instruction("pop r9");                                              // restore r9
    emitter.instruction("pop r8");                                              // restore r8
    emitter.instruction("pop rdx");                                             // restore rdx
    emitter.instruction("pop rcx");                                             // restore rcx
    emitter.instruction("pop rax");                                             // restore rax
    emitter.instruction("ret");                                                 // return with every argument untouched
}

/// `__rt_hash_cursor_carry`: preserves every general register.
fn emit_carry_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    // -- move the positions along when the entry storage is rebuilt: rdi = hash, rsi = rebuild --
    emitter.label_global("__rt_hash_cursor_carry");
    emitter.instruction("push rax");                                            // preserve rax
    emitter.instruction("push rcx");                                            // preserve rcx
    emitter.instruction("push rdx");                                            // preserve rdx
    emitter.instruction("push r8");                                             // preserve r8
    emitter.instruction("push r9");                                             // preserve r9
    emitter.instruction("push r10");                                            // preserve r10
    emitter.instruction("push r11");                                            // preserve r11
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_hcur_carry_done");
    emitter.instruction("mov ecx, DWORD PTR [r9 + 4]");                         // tracking word
    emitter.instruction("test ecx, ecx");                                       // tracked?
    emitter.instruction("jle __rt_hcur_carry_done");                            // untracked, or a list without positions
    emitter.instruction("mov rax, QWORD PTR [rdi + 24]");                       // first old slot
    emitter.instruction("mov rdx, QWORD PTR [rsi + 24]");                       // first new slot
    emitter.label("__rt_hcur_carry_loop");
    emitter.instruction("cmp rax, -1");                                         // passed the old tail?
    emitter.instruction("je __rt_hcur_carry_done");                             // finished
    emitter.instruction("cmp rdx, -1");                                         // passed the new tail?
    emitter.instruction("je __rt_hcur_carry_done");                             // finished
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rax");
    emit_slot_x86_64(emitter, "r10", "r9", "r11", "__rt_hcur_carry_done");
    emitter.instruction("mov ecx, DWORD PTR [r9]");                             // old position
    hash_layout::emit_entry_address(emitter, "r8", "rsi", "rdx");
    emit_slot_x86_64(emitter, "r8", "r9", "r11", "__rt_hcur_carry_done");
    emitter.instruction("mov DWORD PTR [r9], ecx");                             // same position in the new storage
    emitter.instruction("mov rax, QWORD PTR [r10 + 56]");                       // next old slot
    emitter.instruction("mov rdx, QWORD PTR [r8 + 56]");                        // next new slot
    emitter.instruction("jmp __rt_hcur_carry_loop");                            // continue
    emitter.label("__rt_hcur_carry_done");
    emitter.instruction("pop r11");                                             // restore r11
    emitter.instruction("pop r10");                                             // restore r10
    emitter.instruction("pop r9");                                              // restore r9
    emitter.instruction("pop r8");                                              // restore r8
    emitter.instruction("pop rdx");                                             // restore rdx
    emitter.instruction("pop rcx");                                             // restore rcx
    emitter.instruction("pop rax");                                             // restore rax
    emitter.instruction("ret");                                                 // return with every argument untouched
}

/// `__rt_array_cursor_dup`: preserves every general register.
fn emit_dup_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    // -- a PHP array duplication: rdi = source, rsi = its copy --
    emitter.label_global("__rt_array_cursor_dup");
    emitter.instruction("push rax");                                            // preserve rax
    emitter.instruction("push rcx");                                            // preserve rcx
    emitter.instruction("push rdx");                                            // preserve rdx
    emitter.instruction("push r8");                                             // preserve r8
    emitter.instruction("push r9");                                             // preserve r9
    emitter.instruction("push r10");                                            // preserve r10
    emitter.instruction("push r11");                                            // preserve r11
    emitter.instruction("xor eax, eax");                                        // a static source is rewound
    emitter.instruction("xor edx, edx");                                        // and untracked
    emitter.instruction("xor r11d, r11d");                                      // with no gap position
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_hcur_dup_write");
    emitter.instruction("mov eax, DWORD PTR [r9]");                             // source pointer
    emitter.instruction("xor ecx, ecx");                                        // rewound position
    emitter.instruction("cmp rax, QWORD PTR [rdi]");                            // still on an element?
    emitter.instruction("cmovae eax, ecx");                                     // PHP rewinds a copy whose pointer ran off the end
    emitter.instruction("mov r10, QWORD PTR [rdi - 8]");                        // heap kind word
    emitter.instruction("and r10d, 0xff");                                      // isolate the kind
    emitter.instruction("cmp r10d, 3");                                         // associative array?
    emitter.instruction("jne __rt_hcur_dup_write");                             // only hashes are tracked
    emitter.instruction("mov edx, DWORD PTR [r9 + 4]");                         // source tracking word
    emitter.instruction("mov r11d, DWORD PTR [r9 + 8]");                        // source gap position
    emitter.label("__rt_hcur_dup_write");
    emit_slot_x86_64(emitter, "rsi", "r9", "r10", "__rt_hcur_dup_done");
    emitter.instruction("mov DWORD PTR [r9], eax");                             // install the pointer on the copy
    emitter.instruction("mov r10, QWORD PTR [rsi - 8]");                        // heap kind word of the copy
    emitter.instruction("and r10d, 0xff");                                      // isolate the kind
    emitter.instruction("cmp r10d, 3");                                         // associative array?
    emitter.instruction("jne __rt_hcur_dup_done");                              // nothing else to carry
    emitter.instruction("mov DWORD PTR [r9 + 4], edx");                         // the copy keeps the capacity
    emitter.instruction("mov DWORD PTR [r9 + 8], r11d");                        // and the gap position
    emitter.instruction("test edx, edx");                                       // tracked?
    emitter.instruction("jle __rt_hcur_dup_done");                              // untracked, or a list without positions
    emitter.instruction("push rdi");                                            // preserve the source argument
    emitter.instruction("sub rsp, 8");                                          // align the stack for the call
    emitter.instruction("mov rdi, rsi");                                        // number the copy
    emitter.instruction("call __rt_hash_cursor_renumber");                      // PHP's copy of a hash has no holes
    emitter.instruction("add rsp, 8");                                          // release the alignment slot
    emitter.instruction("pop rdi");                                             // restore the source argument
    emitter.label("__rt_hcur_dup_done");
    emitter.instruction("pop r11");                                             // restore r11
    emitter.instruction("pop r10");                                             // restore r10
    emitter.instruction("pop r9");                                              // restore r9
    emitter.instruction("pop r8");                                              // restore r8
    emitter.instruction("pop rdx");                                             // restore rdx
    emitter.instruction("pop rcx");                                             // restore rcx
    emitter.instruction("pop rax");                                             // restore rax
    emitter.instruction("ret");                                                 // return with every argument untouched
}
