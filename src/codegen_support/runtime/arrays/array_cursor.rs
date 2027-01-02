//! Purpose:
//! Owns the side table that holds PHP's internal array pointer for every indexed
//! and associative array, and the helpers that copy, rewind and adjust it.
//!
//! Called from:
//! - Array clone, growth and promotion emitters, `__rt_hash_unset`, the pointer
//!   builtins' helpers, `__rt_heap_free` and the web-request heap reset.
//!
//! Key details:
//! - `_array_cursor_index` is direct-mapped like `_obj_handle_index`: one `u32` per
//!   16-byte granule of `_heap_buf`, so no array header changes shape and nothing is
//!   allocated. Two live blocks never share a granule.
//! - A cursor is the ordinal of the current element in iteration order. It is invalid
//!   when it is not below the element count, so appending to an array whose pointer
//!   ran off the end makes the new element current, as PHP does.
//! - Static and foreign pointers have no slot: they read as `0` and ignore writes.
//! - `__rt_heap_free` and `__rt_heap_alloc` clear a block's slot, so a new block starts
//!   rewound even when it begins inside storage that held entry positions.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::arrays::hash_layout;

use super::cursor_links::emit_cursor_links;
use super::cursor_positions::emit_cursor_positions;
use super::array_internal_pointer::{emit_normalize_aarch64, emit_normalize_x86_64};

/// Data symbol of the per-granule cursor table.
pub(crate) const CURSOR_TABLE: &str = "_array_cursor_index";

/// Data symbol of the per-granule table indexing the records of linked arrays.
pub(crate) const LINK_TABLE: &str = "_array_link_index";

/// Leaves the address of `pointer`'s cursor slot in `slot`, or branches to `miss`.
///
/// AArch64 only; clobbers `slot`, `scratch` and the condition flags.
pub(super) fn emit_slot_aarch64(
    emitter: &mut Emitter,
    pointer: &str,
    slot: &str,
    scratch: &str,
    miss: &str,
) {
    // -- map a managed-heap payload to its cursor slot --
    abi::emit_symbol_address(emitter, slot, "_heap_buf");
    emitter.instruction(&format!("subs {slot}, {pointer}, {slot}"));            // heap-relative payload offset
    emitter.instruction(&format!("b.lo {miss}"));                               // static storage below the heap has no slot
    abi::emit_symbol_address(emitter, scratch, "_heap_off");
    emitter.instruction(&format!("ldr {scratch}, [{scratch}]"));                // current heap extent
    emitter.instruction(&format!("cmp {slot}, {scratch}"));                     // is the pointer inside the live heap?
    emitter.instruction(&format!("b.hs {miss}"));                               // foreign pointers have no slot
    emitter.instruction(&format!("lsr {slot}, {slot}, #4"));                    // 16-byte granule index
    abi::emit_symbol_address(emitter, scratch, CURSOR_TABLE);
    emitter.instruction(&format!("add {slot}, {scratch}, {slot}, lsl #2"));     // address of the u32 cursor
}

/// Leaves the address of `pointer`'s cursor slot in `slot`, or branches to `miss`.
///
/// x86_64 only; clobbers `slot`, `scratch` and the flags.
pub(super) fn emit_slot_x86_64(
    emitter: &mut Emitter,
    pointer: &str,
    slot: &str,
    scratch: &str,
    miss: &str,
) {
    // -- map a managed-heap payload to its cursor slot --
    abi::emit_symbol_address(emitter, scratch, "_heap_buf");
    emitter.instruction(&format!("mov {slot}, {pointer}"));                     // candidate payload address
    emitter.instruction(&format!("sub {slot}, {scratch}"));                     // heap-relative payload offset
    emitter.instruction(&format!("jb {miss}"));                                 // static storage below the heap has no slot
    abi::emit_symbol_address(emitter, scratch, "_heap_off");
    emitter.instruction(&format!("cmp {slot}, QWORD PTR [{scratch}]"));         // is the pointer inside the live heap?
    emitter.instruction(&format!("jae {miss}"));                                // foreign pointers have no slot
    emitter.instruction(&format!("shr {slot}, 4"));                             // 16-byte granule index
    abi::emit_symbol_address(emitter, scratch, CURSOR_TABLE);
    emitter.instruction(&format!("lea {slot}, [{scratch} + {slot} * 4]"));      // address of the u32 cursor
}

/// Emits `__rt_array_cursor_copy`, `__rt_array_cursor_rewind` and
/// `__rt_array_cursor_unset`.
pub fn emit_array_cursor(emitter: &mut Emitter) {
    emit_cursor_positions(emitter);
    emit_cursor_links(emitter);
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_copy_aarch64(emitter);
            emit_rewind_aarch64(emitter);
            emit_compact_aarch64(emitter);
            emit_unset_aarch64(emitter);
            emit_unshare_aarch64(emitter);
            emit_get_set_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_copy_x86_64(emitter);
            emit_rewind_x86_64(emitter);
            emit_compact_x86_64(emitter);
            emit_unset_x86_64(emitter);
            emit_unshare_x86_64(emitter);
            emit_get_set_x86_64(emitter);
        }
    }
}

/// `__rt_array_cursor_copy`: x0 = source array, x1 = its new copy. Preserves every
/// register; the condition flags are clobbered.
fn emit_copy_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_copy ---");
    emitter.label_global("__rt_array_cursor_copy");
    // -- carry the source pointer position over to the new storage --
    emitter.instruction("stp x9, x10, [sp, #-32]!");                            // preserve the scratch pair
    emitter.instruction("str x11, [sp, #16]");                                  // preserve the cursor register
    emitter.instruction("mov w11, #0");                                         // a static source is rewound
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_array_cursor_copy_read");
    emitter.instruction("ldr w11, [x9]");                                       // source cursor
    // -- writing to a shared array duplicates it: PHP rewinds a pointer past the end --
    emitter.instruction("ldr w10, [x0, #-12]");                                 // source reference count
    emitter.instruction("cmp w10, #1");                                         // shared with another holder?
    emitter.instruction("b.ls __rt_array_cursor_copy_read");                    // a private array only moves
    emitter.instruction("ldr x10, [x0]");                                       // element count
    emitter.instruction("cmp x11, x10");                                        // still on an element?
    emitter.instruction("csel w11, w11, wzr, lo");                              // the duplicate starts over otherwise
    emitter.label("__rt_array_cursor_copy_read");
    emit_slot_aarch64(emitter, "x1", "x9", "x10", "__rt_array_cursor_copy_done");
    emitter.instruction("str w11, [x9]");                                       // install it on the copy
    emitter.label("__rt_array_cursor_copy_done");
    // -- restore the caller registers --
    emitter.instruction("ldr x11, [sp, #16]");                                  // restore the cursor register
    emitter.instruction("ldp x9, x10, [sp], #32");                              // restore the scratch pair
    emitter.instruction("ret");                                                 // return with every argument untouched
}

/// `__rt_array_cursor_copy`: rdi = source array, rsi = its new copy. Preserves every
/// general register; the flags are clobbered.
fn emit_copy_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_copy ---");
    emitter.label_global("__rt_array_cursor_copy");
    // -- carry the source pointer position over to the new storage --
    emitter.instruction("push r9");                                             // preserve the slot register
    emitter.instruction("push r10");                                            // preserve the scratch register
    emitter.instruction("push r11");                                            // preserve the cursor register
    emitter.instruction("xor r11d, r11d");                                      // a static source is rewound
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_array_cursor_copy_read");
    emitter.instruction("mov r11d, DWORD PTR [r9]");                            // source cursor
    // -- writing to a shared array duplicates it: PHP rewinds a pointer past the end --
    emitter.instruction("cmp DWORD PTR [rdi - 12], 1");                         // shared with another holder?
    emitter.instruction("jbe __rt_array_cursor_copy_read");                     // a private array only moves
    emitter.instruction("cmp r11, QWORD PTR [rdi]");                            // still on an element?
    emitter.instruction("jb __rt_array_cursor_copy_read");                      // the duplicate keeps a valid pointer
    emitter.instruction("xor r11d, r11d");                                      // and starts over otherwise
    emitter.label("__rt_array_cursor_copy_read");
    emit_slot_x86_64(emitter, "rsi", "r9", "r10", "__rt_array_cursor_copy_done");
    emitter.instruction("mov DWORD PTR [r9], r11d");                            // install it on the copy
    emitter.label("__rt_array_cursor_copy_done");
    // -- restore the caller registers --
    emitter.instruction("pop r11");                                             // restore the cursor register
    emitter.instruction("pop r10");                                             // restore the scratch register
    emitter.instruction("pop r9");                                              // restore the slot register
    emitter.instruction("ret");                                                 // return with every argument untouched
}

/// `__rt_array_cursor_rewind`: x0 = array, hash or boxed Mixed cell holding one.
fn emit_rewind_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_rewind ---");
    emitter.label_global("__rt_array_cursor_rewind");
    emit_normalize_aarch64(emitter, "__rt_acur_rewind", "__rt_acur_rewind_done");
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_acur_rewind_done");
    // -- point at the first element again --
    emitter.instruction("str wzr, [x9]");                                       // cursor 0
    // -- an explicit move leaves no gap position behind; only hashes hold one --
    emitter.instruction("ldr x13, [x0, #-8]");                                  // heap kind word
    emitter.instruction("and x13, x13, #0xff");                                 // isolate the kind
    emitter.instruction("cmp x13, #3");                                         // associative array?
    emitter.instruction("b.ne __rt_acur_rewind_gap");                           // indexed arrays have none
    emitter.instruction("str wzr, [x9, #8]");                                   // forget it
    emitter.label("__rt_acur_rewind_gap");
    emitter.label("__rt_acur_rewind_done");
    emitter.instruction("ret");                                                 // nothing to report
}

/// `__rt_array_cursor_compact`: like the rewind, for operations that rebuild the array.
fn emit_compact_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_compact ---");
    emitter.label_global("__rt_array_cursor_compact");
    emit_normalize_aarch64(emitter, "__rt_acur_compact", "__rt_acur_compact_done");
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_acur_compact_done");
    // -- point at the first element again --
    emitter.instruction("str wzr, [x9]");                                       // cursor 0
    emitter.instruction("str wzr, [x9, #4]");                                   // PHP rebuilds the array without empty positions
    // -- an explicit move leaves no gap position behind; only hashes hold one --
    emitter.instruction("ldr x13, [x0, #-8]");                                  // heap kind word
    emitter.instruction("and x13, x13, #0xff");                                 // isolate the kind
    emitter.instruction("cmp x13, #3");                                         // associative array?
    emitter.instruction("b.ne __rt_acur_compact_gap");                          // indexed arrays have none
    emitter.instruction("str wzr, [x9, #8]");                                   // forget it
    emitter.label("__rt_acur_compact_gap");
    emitter.label("__rt_acur_compact_done");
    emitter.instruction("ret");                                                 // nothing to report
}

/// `__rt_array_cursor_rewind`: rdi = array, hash or boxed Mixed cell holding one.
fn emit_rewind_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_rewind ---");
    emitter.label_global("__rt_array_cursor_rewind");
    emit_normalize_x86_64(emitter, "__rt_acur_rewind", "__rt_acur_rewind_done");
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_acur_rewind_done");
    // -- point at the first element again --
    emitter.instruction("mov DWORD PTR [r9], 0");                               // cursor 0
    // -- an explicit move leaves no gap position behind; only hashes hold one --
    emitter.instruction("cmp BYTE PTR [rdi - 8], 3");                           // associative array?
    emitter.instruction("jne __rt_acur_rewind_gap");                            // indexed arrays have none
    emitter.instruction("mov DWORD PTR [r9 + 8], 0");                           // forget it
    emitter.label("__rt_acur_rewind_gap");
    emitter.label("__rt_acur_rewind_done");
    emitter.instruction("ret");                                                 // nothing to report
}

/// `__rt_array_cursor_compact`: like the rewind, for operations that rebuild the array.
fn emit_compact_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_compact ---");
    emitter.label_global("__rt_array_cursor_compact");
    emit_normalize_x86_64(emitter, "__rt_acur_compact", "__rt_acur_compact_done");
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_acur_compact_done");
    // -- point at the first element again --
    emitter.instruction("mov DWORD PTR [r9], 0");                               // cursor 0
    emitter.instruction("mov DWORD PTR [r9 + 4], 0");                           // PHP rebuilds the array without empty positions
    // -- an explicit move leaves no gap position behind; only hashes hold one --
    emitter.instruction("cmp BYTE PTR [rdi - 8], 3");                           // associative array?
    emitter.instruction("jne __rt_acur_compact_gap");                           // indexed arrays have none
    emitter.instruction("mov DWORD PTR [r9 + 8], 0");                           // forget it
    emitter.label("__rt_acur_compact_gap");
    emitter.label("__rt_acur_compact_done");
    emitter.instruction("ret");                                                 // nothing to report
}

/// `__rt_array_cursor_unset`: x0 = hash, x1 = physical slot about to be unlinked.
///
/// Removing an element before the current one shifts its ordinal down by one; removing
/// the current one leaves the ordinal on its successor. The removed entry's ordinal is
/// found by walking from it to the nearer end of the table, so removals at either end cost
/// the same however long the table is. Preserves x0-x7 and x30.
fn emit_unset_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_unset ---");
    emitter.label_global("__rt_array_cursor_unset");
    // -- follow PHP's empty positions from the first removal on --
    emitter.instruction("str x30, [sp, #-16]!");                                // preserve the return address
    emitter.instruction("bl __rt_hash_cursor_track");                           // record the layout while it has no holes
    emitter.instruction("ldr x30, [sp], #16");                                  // restore the return address
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_acur_unset_done");
    // -- a rewound pointer never moves on removal --
    // -- a tail removal can trim PHP's slots back past a gap position --
    emitter.instruction("ldr w12, [x9, #8]");                                   // position remembered inside a gap
    emitter.instruction("cbz w12, __rt_acur_unset_no_gap");                     // none
    emitter.instruction("mov x10, #64");                                        // entry stride for the address helper
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x1");
    emitter.instruction("ldr x14, [x10, #56]");                                 // is the removed entry the tail?
    emitter.instruction("cmn x14, #1");                                         // only a tail removal trims
    emitter.instruction("b.ne __rt_acur_unset_no_gap");                         // the gap stays
    emitter.instruction("ldr x13, [x10, #48]");                                 // the new tail
    emitter.instruction("mov x14, #0");                                         // an emptied table has no slots
    emitter.instruction("cmn x13, #1");                                         // is anything left?
    emitter.instruction("b.eq __rt_acur_unset_trim");                           // no
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x13");
    emitter.instruction("ldr x14, [x10, #8]");                                  // new tail key
    emitter.instruction("add x14, x14, #1");                                    // slots PHP still uses
    emitter.label("__rt_acur_unset_trim");
    emitter.instruction("sub w12, w12, #1");                                    // remove the bias
    emitter.instruction("cmp x14, x12");                                        // does the gap survive the trim?
    emitter.instruction("b.gt __rt_acur_unset_no_gap");                         // yes
    emitter.instruction("str wzr, [x9, #8]");                                   // the pointer is past the end again
    emitter.instruction("ldr x15, [x0]");                                       // element count, still counting the removed entry
    emitter.instruction("sub w11, w15, #1");                                    // the new end
    emitter.instruction("str w11, [x9]");                                       // publish the clamped pointer
    emitter.instruction("ret");                                                 // the table itself is unchanged
    emitter.label("__rt_acur_unset_no_gap");
    emitter.instruction("ldr w11, [x9]");                                       // current ordinal
    emitter.instruction("cbz w11, __rt_acur_unset_done");                       // nothing precedes the first element
    // -- an invalid pointer is past every entry, so it follows the count down --
    emitter.instruction("ldr x15, [x0]");                                       // element count, still counting the removed entry
    emitter.instruction("cmp x11, x15");                                        // has the pointer run off the end?
    emitter.instruction("b.hs __rt_acur_unset_past");                           // then it stays just past the end
    // -- walk both ways from the removed entry; the nearer end gives its ordinal --
    emitter.instruction("mov x10, #64");                                        // entry stride for the address helper
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x1");
    emitter.instruction("ldr x12, [x10, #48]");                                 // previous slot in insertion order
    emitter.instruction("ldr x14, [x10, #56]");                                 // next slot in insertion order
    emitter.instruction("mov x13, #0");                                         // steps taken from the removed entry
    emitter.label("__rt_acur_unset_walk");
    emitter.instruction("cmp x13, x11");                                        // already as far from the head as the current element?
    emitter.instruction("b.hs __rt_acur_unset_done");                           // then the removed entry is not before it
    emitter.instruction("cmn x12, #1");                                         // did the backward walk pass the head?
    emitter.instruction("b.eq __rt_acur_unset_shift");                          // its ordinal is the step count, below the pointer
    emitter.instruction("cmn x14, #1");                                         // did the forward walk pass the tail?
    emitter.instruction("b.eq __rt_acur_unset_from_tail");                      // count the ordinal from the end
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x12");
    emitter.instruction("ldr x12, [x10, #48]");                                 // one step back
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x14");
    emitter.instruction("ldr x14, [x10, #56]");                                 // one step forward
    emitter.instruction("add x13, x13, #1");                                    // count the step
    emitter.instruction("b __rt_acur_unset_walk");                              // keep walking
    emitter.label("__rt_acur_unset_from_tail");
    emitter.instruction("sub x15, x15, #1");                                    // the tail ordinal
    emitter.instruction("sub x15, x15, x13");                                   // the removed ordinal
    emitter.instruction("cmp x15, x11");                                        // is it before the current element?
    emitter.instruction("b.hs __rt_acur_unset_done");                           // no, the pointer keeps its ordinal
    emitter.instruction("b __rt_acur_unset_shift");                             // it is before the current element
    emitter.label("__rt_acur_unset_past");
    emitter.instruction("mov x10, #64");                                        // entry stride for the address helper
    hash_layout::emit_entry_address(emitter, "x10", "x0", "x1");
    emitter.instruction("ldr x14, [x10, #56]");                                 // is the removed entry the tail?
    emitter.instruction("cmn x14, #1");                                         // a tail removal trims PHP's used slots
    emitter.instruction("b.ne __rt_acur_unset_shift");                          // otherwise the pointer keeps its position
    emitter.instruction("sub w11, w15, #1");                                    // PHP clamps the pointer to the new end
    emitter.instruction("str w11, [x9]");                                       // publish the clamped pointer
    emitter.instruction("ret");                                                 // the table itself is unchanged
    emitter.label("__rt_acur_unset_shift");
    emitter.instruction("sub w11, w11, #1");                                    // the current element moved down by one
    emitter.instruction("str w11, [x9]");                                       // publish the adjusted ordinal
    emitter.label("__rt_acur_unset_done");
    emitter.instruction("ret");                                                 // the table itself is unchanged
}

/// `__rt_array_cursor_unset`: rdi = hash, rsi = physical slot about to be unlinked.
///
/// Mirrors the AArch64 rule and preserves every argument register.
fn emit_unset_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_unset ---");
    emitter.label_global("__rt_array_cursor_unset");
    // -- preserve the scratch registers of the caller --
    emitter.instruction("push rax");                                            // preserve rax
    emitter.instruction("push rcx");                                            // preserve rcx
    emitter.instruction("push r9");                                             // preserve r9
    emitter.instruction("push r10");                                            // preserve r10
    emitter.instruction("push r11");                                            // preserve r11
    emitter.instruction("push rdx");                                            // preserve rdx
    emitter.instruction("push r8");                                             // preserve r8
    // -- follow PHP's empty positions from the first removal on --
    emitter.instruction("call __rt_hash_cursor_track");                         // record the layout while it has no holes
    emit_slot_x86_64(emitter, "rdi", "r9", "r10", "__rt_acur_unset_done");
    // -- a rewound pointer never moves on removal --
    // -- a tail removal can trim PHP's slots back past a gap position --
    emitter.instruction("mov eax, DWORD PTR [r9 + 8]");                         // position remembered inside a gap
    emitter.instruction("test eax, eax");                                       // is there one?
    emitter.instruction("jz __rt_acur_unset_no_gap");                           // none
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rsi");
    emitter.instruction("cmp QWORD PTR [r10 + 56], -1");                        // only a tail removal trims
    emitter.instruction("jne __rt_acur_unset_no_gap");                          // the gap stays
    emitter.instruction("mov rdx, QWORD PTR [r10 + 48]");                       // the new tail
    emitter.instruction("xor ecx, ecx");                                        // an emptied table has no slots
    emitter.instruction("cmp rdx, -1");                                         // is anything left?
    emitter.instruction("je __rt_acur_unset_trim");                             // no
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rdx");
    emitter.instruction("mov rcx, QWORD PTR [r10 + 8]");                        // new tail key
    emitter.instruction("add rcx, 1");                                          // slots PHP still uses
    emitter.label("__rt_acur_unset_trim");
    emitter.instruction("sub eax, 1");                                          // remove the bias
    emitter.instruction("cmp rcx, rax");                                        // does the gap survive the trim?
    emitter.instruction("jg __rt_acur_unset_no_gap");                           // yes
    emitter.instruction("mov DWORD PTR [r9 + 8], 0");                           // the pointer is past the end again
    emitter.instruction("mov r11, QWORD PTR [rdi]");                            // element count, still counting the removed entry
    emitter.instruction("sub r11d, 1");                                         // the new end
    emitter.instruction("mov DWORD PTR [r9], r11d");                            // publish the clamped pointer
    emitter.instruction("jmp __rt_acur_unset_done");                            // restore and return
    emitter.label("__rt_acur_unset_no_gap");
    emitter.instruction("mov r11d, DWORD PTR [r9]");                            // current ordinal
    emitter.instruction("test r11d, r11d");                                     // is the pointer on the first element?
    emitter.instruction("jz __rt_acur_unset_done");                             // nothing precedes it
    // -- an invalid pointer is past every entry, so it follows the count down --
    emitter.instruction("mov r8, QWORD PTR [rdi]");                             // element count, still counting the removed entry
    emitter.instruction("cmp r11, r8");                                         // has the pointer run off the end?
    emitter.instruction("jae __rt_acur_unset_past");                            // then it stays just past the end
    // -- walk both ways from the removed entry; the nearer end gives its ordinal --
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rsi");
    emitter.instruction("mov rax, QWORD PTR [r10 + 48]");                       // previous slot in insertion order
    emitter.instruction("mov rdx, QWORD PTR [r10 + 56]");                       // next slot in insertion order
    emitter.instruction("xor ecx, ecx");                                        // steps taken from the removed entry
    emitter.label("__rt_acur_unset_walk");
    emitter.instruction("cmp rcx, r11");                                        // already as far from the head as the current element?
    emitter.instruction("jae __rt_acur_unset_done");                            // then the removed entry is not before it
    emitter.instruction("cmp rax, -1");                                         // did the backward walk pass the head?
    emitter.instruction("je __rt_acur_unset_shift");                            // its ordinal is the step count, below the pointer
    emitter.instruction("cmp rdx, -1");                                         // did the forward walk pass the tail?
    emitter.instruction("je __rt_acur_unset_from_tail");                        // count the ordinal from the end
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rax");
    emitter.instruction("mov rax, QWORD PTR [r10 + 48]");                       // one step back
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rdx");
    emitter.instruction("mov rdx, QWORD PTR [r10 + 56]");                       // one step forward
    emitter.instruction("add rcx, 1");                                          // count the step
    emitter.instruction("jmp __rt_acur_unset_walk");                            // keep walking
    emitter.label("__rt_acur_unset_from_tail");
    emitter.instruction("sub r8, 1");                                           // the tail ordinal
    emitter.instruction("sub r8, rcx");                                         // the removed ordinal
    emitter.instruction("cmp r8, r11");                                         // is it before the current element?
    emitter.instruction("jae __rt_acur_unset_done");                            // no, the pointer keeps its ordinal
    emitter.instruction("jmp __rt_acur_unset_shift");                           // it is before the current element
    emitter.label("__rt_acur_unset_past");
    hash_layout::emit_entry_address(emitter, "r10", "rdi", "rsi");
    emitter.instruction("cmp QWORD PTR [r10 + 56], -1");                        // a tail removal trims PHP's used slots
    emitter.instruction("jne __rt_acur_unset_shift");                           // otherwise the pointer keeps its position
    emitter.instruction("mov r11, r8");                                         // element count, still counting the removed entry
    emitter.label("__rt_acur_unset_shift");
    emitter.instruction("sub r11d, 1");                                         // the current element moved down by one
    emitter.instruction("mov DWORD PTR [r9], r11d");                            // publish the adjusted ordinal
    emitter.label("__rt_acur_unset_done");
    // -- restore the caller registers --
    emitter.instruction("pop r8");                                              // restore r8
    emitter.instruction("pop rdx");                                             // restore rdx
    emitter.instruction("pop r11");                                             // restore r11
    emitter.instruction("pop r10");                                             // restore r10
    emitter.instruction("pop r9");                                              // restore r9
    emitter.instruction("pop rcx");                                             // restore rcx
    emitter.instruction("pop rax");                                             // restore rax
    emitter.instruction("ret");                                                 // the table itself is unchanged
}

/// `__rt_array_ptr_unshare`: x0 = separated Mixed cell. Gives it a private array payload
/// before its pointer moves, so other holders keep their position.
fn emit_unshare_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_ptr_unshare ---");
    emitter.label_global("__rt_array_ptr_unshare");
    // -- look for an array payload; its heap kind, not the cell tag, names the layout --
    emitter.instruction("ldr x9, [x0]");                                        // cell runtime tag
    emitter.instruction("sub x9, x9, #4");                                      // array tags are 4 and 5
    emitter.instruction("cmp x9, #1");                                          // is it an array?
    emitter.instruction("b.hi __rt_aptr_unshare_done");                         // nothing else has a pointer
    // -- separate the payload and publish it in the cell --
    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // frame for the split
    emitter.instruction("str x0, [sp, #16]");                                   // keep the cell
    emitter.instruction("ldr x0, [x0, #8]");                                    // shared payload
    emitter.instruction("ldr x9, [x0, #-8]");                                   // payload heap kind
    emitter.instruction("and x9, x9, #0xff");                                   // isolate the kind byte
    emitter.instruction("cmp x9, #3");                                          // associative storage?
    emitter.instruction("b.eq __rt_aptr_unshare_hash");                         // split the table
    emitter.instruction("bl __rt_array_ensure_unique");                         // private array
    emitter.instruction("b __rt_aptr_unshare_publish");                         // store it
    emitter.label("__rt_aptr_unshare_hash");
    emitter.instruction("bl __rt_hash_ensure_unique");                          // private table
    emitter.label("__rt_aptr_unshare_publish");
    emitter.instruction("ldr x9, [sp, #16]");                                   // cell
    emitter.instruction("str x0, [x9, #8]");                                    // publish the private payload
    emitter.instruction("ldp x29, x30, [sp], #32");                             // release the frame
    emitter.label("__rt_aptr_unshare_done");
    emitter.instruction("ret");                                                 // done
}

/// `__rt_array_ptr_unshare`: rdi = separated Mixed cell; mirrors the AArch64 helper.
fn emit_unshare_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_ptr_unshare ---");
    emitter.label_global("__rt_array_ptr_unshare");
    // -- look for an array payload; its heap kind, not the cell tag, names the layout --
    emitter.instruction("mov rax, QWORD PTR [rdi]");                            // cell runtime tag
    emitter.instruction("sub rax, 4");                                          // array tags are 4 and 5
    emitter.instruction("cmp rax, 1");                                          // is it an array?
    emitter.instruction("ja __rt_aptr_unshare_done");                           // nothing else has a pointer
    // -- separate the payload and publish it in the cell --
    emitter.instruction("push rbp");                                            // frame for the split
    emitter.instruction("mov rbp, rsp");                                        // stable base
    emitter.instruction("push rdi");                                            // keep the cell
    emitter.instruction("sub rsp, 8");                                          // align the stack
    emitter.instruction("mov rdi, QWORD PTR [rdi + 8]");                        // shared payload
    emitter.instruction("cmp BYTE PTR [rdi - 8], 3");                           // associative storage?
    emitter.instruction("je __rt_aptr_unshare_hash");                           // split the table
    emitter.instruction("call __rt_array_ensure_unique");                       // private array
    emitter.instruction("jmp __rt_aptr_unshare_publish");                       // store it
    emitter.label("__rt_aptr_unshare_hash");
    emitter.instruction("call __rt_hash_ensure_unique");                        // private table
    emitter.label("__rt_aptr_unshare_publish");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // cell
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // publish the private payload
    emitter.instruction("leave");                                               // release the frame
    emitter.label("__rt_aptr_unshare_done");
    emitter.instruction("ret");                                                 // done
}

/// `__rt_array_cursor_get` (x0 = array, hash or boxed cell; returns the ordinal) and
/// `__rt_array_cursor_set` (x0 = boxed array cell, x1 = ordinal), the pointer as `eval()`
/// reaches it. An ordinal at or past the element count means no current element.
fn emit_get_set_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_get / array_cursor_set ---");
    emitter.label_global("__rt_array_cursor_get");
    // -- read the pointer of whatever container the operand reaches --
    super::array_internal_pointer::emit_normalize_aarch64(emitter, "__rt_acur_get", "__rt_acur_get_zero");
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_acur_get_zero");
    emitter.instruction("ldr w0, [x9]");                                        // stored ordinal
    emitter.instruction("ret");                                                 // hand it back
    emitter.label("__rt_acur_get_zero");
    emitter.instruction("mov x0, #0");                                          // anything else is rewound
    emitter.instruction("ret");                                                 // done
    emitter.label_global("__rt_array_cursor_set");
    // -- separate the array from its copies before moving its pointer --
    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // frame for the split
    emitter.instruction("str x1, [sp, #16]");                                   // keep the ordinal
    emitter.instruction("bl __rt_mixed_deref");                                 // follow a referenced cell
    emitter.instruction("str x0, [sp, #24]");                                   // keep the array cell
    emitter.instruction("bl __rt_array_ptr_unshare");                           // private payload
    emitter.instruction("ldr x0, [sp, #24]");                                   // array cell
    emitter.instruction("ldr x1, [sp, #16]");                                   // ordinal
    emitter.instruction("ldp x29, x30, [sp], #32");                             // release the frame
    emitter.instruction("cmn x1, #1");                                          // a request to separate only?
    emitter.instruction("b.eq __rt_acur_set_done");                             // yes, the pointer stays
    super::array_internal_pointer::emit_normalize_aarch64(emitter, "__rt_acur_set", "__rt_acur_set_done");
    emit_slot_aarch64(emitter, "x0", "x9", "x10", "__rt_acur_set_done");
    emitter.instruction("str w1, [x9]");                                        // install the ordinal
    // -- an explicit move leaves no gap position behind; only hashes hold one --
    emitter.instruction("ldr x10, [x0, #-8]");                                  // heap kind word
    emitter.instruction("and x10, x10, #0xff");                                 // isolate the kind
    emitter.instruction("cmp x10, #3");                                         // associative array?
    emitter.instruction("b.ne __rt_acur_set_done");                             // indexed arrays have none
    emitter.instruction("str wzr, [x9, #8]");                                   // forget it
    emitter.label("__rt_acur_set_done");
    emitter.instruction("ret");                                                 // done
}

/// `__rt_array_cursor_get` (rdi = array, hash or boxed cell; returns the ordinal) and
/// `__rt_array_cursor_set` (rdi = boxed array cell, rsi = ordinal).
fn emit_get_set_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_cursor_get / array_cursor_set ---");
    emitter.label_global("__rt_array_cursor_get");
    // -- read the pointer of whatever container the operand reaches --
    super::array_internal_pointer::emit_normalize_x86_64(emitter, "__rt_acur_get", "__rt_acur_get_zero");
    emit_slot_x86_64(emitter, "rdi", "r10", "r11", "__rt_acur_get_zero");
    emitter.instruction("mov eax, DWORD PTR [r10]");                            // stored ordinal
    emitter.instruction("ret");                                                 // hand it back
    emitter.label("__rt_acur_get_zero");
    emitter.instruction("xor eax, eax");                                        // anything else is rewound
    emitter.instruction("ret");                                                 // done
    emitter.label_global("__rt_array_cursor_set");
    // -- separate the array from its copies before moving its pointer --
    emitter.instruction("push rbp");                                            // frame for the split
    emitter.instruction("mov rbp, rsp");                                        // stable base
    emitter.instruction("sub rsp, 16");                                         // two locals
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // keep the ordinal
    emitter.instruction("mov rax, rdi");                                        // referenced cell
    emitter.instruction("call __rt_mixed_deref");                               // follow a referenced cell
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // keep the array cell
    emitter.instruction("mov rdi, rax");                                        // array cell
    emitter.instruction("call __rt_array_ptr_unshare");                         // private payload
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // array cell
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // ordinal
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("cmp rsi, -1");                                         // a request to separate only?
    emitter.instruction("je __rt_acur_set_done");                               // yes, the pointer stays
    super::array_internal_pointer::emit_normalize_x86_64(emitter, "__rt_acur_set", "__rt_acur_set_done");
    emit_slot_x86_64(emitter, "rdi", "r10", "r11", "__rt_acur_set_done");
    emitter.instruction("mov DWORD PTR [r10], esi");                            // install the ordinal
    // -- an explicit move leaves no gap position behind; only hashes hold one --
    emitter.instruction("cmp BYTE PTR [rdi - 8], 3");                           // associative array?
    emitter.instruction("jne __rt_acur_set_done");                              // indexed arrays have none
    emitter.instruction("mov DWORD PTR [r10 + 8], 0");                          // forget it
    emitter.label("__rt_acur_set_done");
    emitter.instruction("ret");                                                 // done
}

/// Clears the slots of the used arena before the web request resets its bump extent.
pub(crate) fn emit_cursor_reset(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::X86_64 => {
            // -- rewind every slot covered by the previous request's arena --
            abi::emit_load_symbol_to_reg(emitter, "rcx", "_heap_off", 0);
            emitter.instruction("add rcx, 15");                                 // round the used extent up to granules
            emitter.instruction("shr rcx, 4");                                  // number of used granules
            abi::emit_symbol_address(emitter, "r8", CURSOR_TABLE);
            abi::emit_symbol_address(emitter, "r9", LINK_TABLE);
            emitter.label("__rt_web_reset_cursor_loop");
            emitter.instruction("test rcx, rcx");                               // all used slots cleared?
            emitter.instruction("jz __rt_web_reset_cursor_done");               // finish
            emitter.instruction("sub rcx, 1");                                  // next used slot from the end
            emitter.instruction("mov DWORD PTR [r8 + rcx * 4], 0");             // rewind it
            emitter.instruction("mov DWORD PTR [r9 + rcx * 4], 0");             // and forget its link
            emitter.instruction("jmp __rt_web_reset_cursor_loop");              // continue
        }
        Arch::AArch64 => {
            // -- rewind every slot covered by the previous request's arena --
            abi::emit_load_symbol_to_reg(emitter, "x9", "_heap_off", 0);
            emitter.instruction("add x9, x9, #15");                             // round the used extent up to granules
            emitter.instruction("lsr x9, x9, #4");                              // number of used granules
            abi::emit_symbol_address(emitter, "x10", CURSOR_TABLE);
            abi::emit_symbol_address(emitter, "x11", LINK_TABLE);
            emitter.label("__rt_web_reset_cursor_loop");
            emitter.instruction("cbz x9, __rt_web_reset_cursor_done");          // all used slots cleared?
            emitter.instruction("sub x9, x9, #1");                              // next used slot from the end
            emitter.instruction("str wzr, [x10, x9, lsl #2]");                  // rewind it
            emitter.instruction("str wzr, [x11, x9, lsl #2]");                  // and forget its link
            emitter.instruction("b __rt_web_reset_cursor_loop");                // continue
        }
    }
    emitter.label("__rt_web_reset_cursor_done");
}
