//! Purpose:
//! Acquires and retires the two independently owned string pairs in a registration row.
//!
//! Called from:
//! - The compiler's stream wrapper and filter registration and retirement emitters.
//!
//! Key details:
//! - Scratch storage holds the two detached pointers across release calls.

use crate::{Arch, Emitter, TargetAbi};

/// Persists and publishes two independent string pairs into the selected row.
/// ARM64 takes both pairs in registers. The x86-64 wrapper has staged the second pair.
pub fn emit_register_row(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("str x6, [sp, #16]");                           // save the free slot base across the persist calls
            emitter.instruction("str x2, [sp, #24]");                           // save the second string pointer across the name persist
            emitter.instruction("str x3, [sp, #32]");                           // save the second string length across the name persist
            emitter.instruction("mov x2, x1");                                  // name length → persist length input
            emitter.instruction("mov x1, x0");                                  // name pointer → persist pointer input
            emitter.instruction("bl __rt_str_persist");                         // x1 = owned name bytes, x2 = length
            emitter.instruction("ldr x6, [sp, #16]");                           // reload the free slot base
            emitter.instruction("str x1, [x6]");                                // owned name pointer
            emitter.instruction("str x2, [x6, #8]");                            // name length
            emitter.instruction("ldr x1, [sp, #24]");                           // second string pointer → persist pointer input
            emitter.instruction("ldr x2, [sp, #32]");                           // second string length → persist length input
            emitter.instruction("bl __rt_str_persist");                         // x1 = owned class name, x2 = length
            emitter.instruction("ldr x6, [sp, #16]");                           // reload the free slot base
            emitter.instruction("str x1, [x6, #16]");                           // owned second string pointer
            emitter.instruction("str x2, [x6, #24]");                           // second string length
        }
        Arch::X86_64 => {
            emitter.instruction("mov QWORD PTR [rbp - 8], r10");                // save the free slot base across the persist calls
            emit_store_staged_pairs_x86_64(emitter);
        }
    }
}

/// Publishes the filter row with the second x86-64 input pair still in registers.
pub fn emit_register_row_with_live_second_pair(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emit_register_row(emitter);
        return;
    }
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // save the free slot base across the persist calls
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the second string pointer across the filter-name persist
    emitter.instruction("mov QWORD PTR [rbp - 24], rcx");                       // save the second string length across the filter-name persist
    emit_store_staged_pairs_x86_64(emitter);
}

/// Copies both input pairs into the row, using the existing x86-64 staging slots.
fn emit_store_staged_pairs_x86_64(emitter: &mut impl Emitter) {
    emitter.instruction("mov rax, rdi");                                        // name pointer → persist pointer input
    emitter.instruction("mov rdx, rsi");                                        // name length → persist length input
    emitter.instruction("call __rt_str_persist");                               // rax = owned name bytes, rdx = length
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the free slot base
    emitter.instruction("mov QWORD PTR [r10], rax");                            // owned name pointer
    emitter.instruction("mov QWORD PTR [r10 + 8], rdx");                        // name length
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // second string pointer → persist pointer input
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // second string length → persist length input
    emitter.instruction("call __rt_str_persist");                               // rax = owned class name, rdx = length
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the free slot base
    emitter.instruction("mov QWORD PTR [r10 + 16], rax");                       // owned second string pointer
    emitter.instruction("mov QWORD PTR [r10 + 24], rdx");                       // second string length
}

/// Clears a two-string row and releases both detached pointers.
pub fn emit_retire_row(emitter: &mut impl TargetAbi, row: &str, frame: &str, scratch: &str) {
    for (source, destination) in [(0, 0), (16, 8)] {
        emitter.emit_load_from_address(scratch, row, source);
        emitter.emit_store_to_address(scratch, frame, destination);
    }
    for offset in [0, 8, 16, 24] {
        emitter.emit_store_zero_to_address(row, offset);
    }
    // -- release each transferred owner after the row no longer publishes it --
    for offset in [0, 8] {
        emitter.emit_load_from_address(row, frame, offset);
        emitter.emit_call_label("__rt_heap_free_safe");
    }
}

/// Saves a runtime string pair across an action that might clobber its registers.
/// AArch64 uses an SP-relative spill and x86-64 uses an RBP-relative spill.
pub fn emit_preserve_result_pair<E: Emitter>(
    emitter: &mut E,
    arm_spill: usize,
    x86_spill: usize,
    x86_pointer_result: &str,
    action: impl FnOnce(&mut E),
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("stp x1, x2, [sp, #{arm_spill}]"));      // save the independent pointer and length
            action(emitter);
            emitter.instruction(&format!("ldp x1, x2, [sp, #{arm_spill}]"));      // recover the independent pair
        }
        Arch::X86_64 => {
            emitter.store_at_offset("rax", x86_spill);
            emitter.store_at_offset("rdx", x86_spill + 8);
            action(emitter);
            emitter.load_at_offset(x86_pointer_result, x86_spill);
            emitter.load_at_offset("rdx", x86_spill + 8);
        }
    }
}

/// Releases the native owned byte block in the caller's architecture-specific spill.
pub fn emit_release_staged_bytes(emitter: &mut impl Emitter, arm_spill: usize, x86_spill: usize) {
    if emitter.arch() == Arch::AArch64 {
        emitter.emit_load_from_address("x0", "sp", arm_spill);
    } else {
        emitter.load_at_offset("rax", x86_spill);
    }
    emitter.emit_call_label("__rt_heap_free_safe");
}

/// Retires a string result that will not be forwarded to the byte consumer.
pub fn emit_retire_owned_result(emitter: &mut impl TargetAbi) {
    let (pointer, _) = emitter.string_result_regs();
    let result = emitter.int_result_reg();
    if result != pointer {
        emitter.emit_reg_move(result, pointer);
    }
    emitter.emit_call_label(crate::cleanup::NativeOwnerRelease::Dynamic.entry());
}

/// Lets a byte consumer borrow the pair and retires its owner when the consumer returns.
pub fn emit_consume_owned_result<E: Emitter>(
    emitter: &mut E,
    owner_slot: usize,
    consume: impl FnOnce(&mut E),
) {
    let (pointer, _) = emitter.string_result_regs();
    crate::frame_owners::emit_store_runtime_slot(emitter, pointer, owner_slot);
    consume(emitter);
    crate::frame_owners::emit_retire_runtime_slot(
        emitter, owner_slot, crate::cleanup::NativeOwnerRelease::Dynamic,
    );
}
