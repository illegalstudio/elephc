//! Purpose:
//! Projects packed and hash array entries through a single native iterator ABI.
//!
//! Called from:
//! - Runtime array comparisons and traversal, via the compiler's runtime emitter.
//!
//! Key details:
//! - Values are borrowed and report canonical tags, regardless of container storage.
//! - Callers retain cells before invoking PHP that might invalidate the source.

use crate::{Arch, Emitter, FrameOffset, values::{packed_slots, scalar_storage}};

/// Emits the ordered array iterator for the active architecture.
pub fn emit_array_iter_next(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emit_array_iter_next_aarch64(emitter),
        Arch::X86_64 => emit_array_iter_next_x86_64(emitter),
    }
}

/// Calls the iterator with its inputs in ABI registers and stages one borrowed entry.
///
/// `entry` points to the tag word in the frame. The cursor and key slots belong to the caller.
pub fn emit_frame_entry(
    emitter: &mut impl Emitter,
    cursor: FrameOffset,
    key: [FrameOffset; 2],
    entry: FrameOffset,
    done: &str,
) {
    emitter.emit_call_label("__rt_array_iter_next");
    let (keys, values) = match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmn x0, #1");                                  // did the iterator report exhaustion?
            (["x1", "x2"], ["x3", "x4", "x5"])
        }
        Arch::X86_64 => {
            emitter.instruction("cmp rax, -1");                                 // did the iterator report exhaustion?
            (["rcx", "rdx"], ["r8", "r9", "r10"])
        }
    };
    emitter.emit_branch_if_equal_wide(done);
    emitter.store_at_offset(emitter.int_result_reg(), cursor.bytes());
    for (register, slot) in keys.into_iter().zip(key) {
        emitter.store_at_offset(register, slot.bytes());
    }
    let entry = entry.bytes();
    for (register, slot) in values.into_iter().zip([entry, entry - 8, entry - 16]) {
        emitter.store_at_offset(register, slot);
    }
}

/// Emits the AArch64 `__rt_array_iter_next` uniform logical iterator.
fn emit_array_iter_next_aarch64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_iter_next ---");
    emitter.label_global("__rt_array_iter_next");

    crate::heap_kind::emit_load_metadata(emitter, "x9", "x0");
    crate::heap_kind::emit_extract_kind_byte(emitter, "x9", "x9");
    crate::heap_kind::emit_compare_kind(emitter, "x9", crate::layout::HASH_KIND); // is the operand a hash container?
    emitter.instruction("b.eq __rt_array_iter_next_hash");                      // hashes delegate to the ordered hash iterator

    // -- packed indexed array: keys are the sequential indices 0..len-1 --
    packed_slots::emit_load_length(emitter, "x10", "x0");
    emitter.instruction("cmp x1, x10");                                         // has the cursor walked past the last element?
    emitter.instruction("b.ge __rt_array_iter_next_done");                      // exhausted packed arrays report the done sentinel
    emitter.instruction("add x13, x1, #1");                                     // x13 = next cursor = index + 1
    packed_slots::emit_project_runtime_value(
        emitter,
        "x0",
        "x1",
        "x3",
        "x4",
        "x5",
        "x14",
        "__rt_array_iter_next_packed_project",
    );
    scalar_storage::emit_normalize_pointer_word_tag(emitter, "x3", "x4", "x9", "__rt_array_iter_next_packed_tag_ready");
    emitter.instruction("mov x0, x13");                                         // x0 = next cursor
    emitter.instruction("mov x2, #-1");                                         // key high word = -1 marks an integer key
    emitter.instruction("ret");                                                 // x1 already holds the integer key = the index

    emitter.label("__rt_array_iter_next_done");
    emitter.instruction("mov x0, #-1");                                         // report the done sentinel (no more entries)
    emitter.instruction("ret");                                                 // return to the lock-step driver

    // -- hash container: reuse the ordered insertion-order iterator and remap its registers --
    emitter.label("__rt_array_iter_next_hash");
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // preserve the caller frame before the nested call
    emitter.instruction("mov x29, sp");                                         // establish a minimal frame for the hash iterator call
    emitter.instruction("bl __rt_hash_iter_next_value");                        // x0=next, x1=key_ptr, x2=key_len, x3=lo, x4=hi, x5=tag
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the caller frame after the hash iterator returns
    emitter.instruction("mov x9, x5");                                          // stash the hash value tag before remapping
    emitter.instruction("mov x10, x3");                                         // stash the hash value low word before remapping
    emitter.instruction("mov x11, x4");                                         // stash the hash value high word before remapping
    emitter.instruction("mov x3, x9");                                          // value tag into the uniform slot
    emitter.instruction("mov x4, x10");                                         // value low word into the uniform slot
    emitter.instruction("mov x5, x11");                                         // value high word into the uniform slot
    scalar_storage::emit_normalize_pointer_word_tag(emitter, "x3", "x4", "x9", "__rt_array_iter_next_hash_tag_ready");
    emitter.instruction("ret");                                                 // x0/x1/x2 already carry next cursor and key (lo, hi)
}

/// Emits the x86_64 `__rt_array_iter_next` uniform logical iterator.
fn emit_array_iter_next_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_iter_next ---");
    emitter.label_global("__rt_array_iter_next");

    crate::heap_kind::emit_load_metadata(emitter, "rax", "rdi");
    crate::heap_kind::emit_extract_kind_byte(emitter, "rax", "rax");
    crate::heap_kind::emit_compare_kind(emitter, "rax", crate::layout::HASH_KIND); // is the operand a hash container?
    emitter.instruction("je __rt_array_iter_next_hash");                        // hashes delegate to the ordered hash iterator

    packed_slots::emit_load_length(emitter, "rax", "rdi");
    emitter.instruction("cmp rsi, rax");                                        // has the cursor walked past the last element?
    emitter.instruction("jge __rt_array_iter_next_done");                       // exhausted packed arrays report the done sentinel
    emitter.instruction("mov rcx, rsi");                                        // key low word = the integer index
    emitter.instruction("mov rdx, -1");                                         // key high word = -1 marks an integer key
    packed_slots::emit_project_runtime_value(
        emitter,
        "rdi",
        "rsi",
        "r8",
        "r9",
        "r10",
        "r11",
        "__rt_array_iter_next_packed_project",
    );
    scalar_storage::emit_normalize_pointer_word_tag(emitter, "r8", "r9", "r11", "__rt_array_iter_next_packed_tag_ready");
    emitter.instruction("lea rax, [rsi + 1]");                                  // next cursor = index + 1
    emitter.instruction("ret");                                                 // rcx/rdx carry the integer key; r8/r9/r10 the value

    emitter.label("__rt_array_iter_next_done");
    emitter.instruction("mov rax, -1");                                         // report the done sentinel (no more entries)
    emitter.instruction("ret");                                                 // return to the lock-step driver

    emitter.label("__rt_array_iter_next_hash");
    emitter.instruction("sub rsp, 8");                                          // align the stack to 16 bytes for the SysV call
    emitter.instruction("call __rt_hash_iter_next_value");                      // rdi=hash, rsi=cursor -> rax=next, rdi=key_ptr, rdx=key_len, rcx=lo, r8=hi, r9=tag
    emitter.instruction("add rsp, 8");                                          // restore the stack pointer after the call
    emitter.instruction("mov r10, r8");                                         // value high word from the hash entry
    emitter.instruction("mov r8, r9");                                          // value tag from the hash entry
    emitter.instruction("mov r9, rcx");                                         // value low word from the hash entry
    emitter.instruction("mov rcx, rdi");                                        // key low word = the entry key pointer / int value
    scalar_storage::emit_normalize_pointer_word_tag(emitter, "r8", "r9", "r11", "__rt_array_iter_next_hash_tag_ready");
    emitter.instruction("ret");                                                 // rax=next cursor, rdx already holds the key high word
}
