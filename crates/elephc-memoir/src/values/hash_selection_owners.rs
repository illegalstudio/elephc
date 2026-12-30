//! Purpose:
//! Owns the native result hash and temporary cast values in associative set operations.
//!
//! Called from:
//! - The compiler's associative array_diff and array_intersect emitters.
//!
//! Key details:
//! - The first string must remain stable across every subsequent string cast.
//! - Each temporary Mixed cell and owned cast string is retired in its native ABI.

use crate::{Arch, Emitter, FrameOffset, activation_records::GUARD_BYTES, guarded_owners::GuardedFrameOwners, hash_layout};
use super::hash_payload::{
    HashPayloadSlots, PayloadTagEncoding, StringSlotStore, emit_classify_for_copy,
    emit_persist_staged_string, emit_retain_staged_pointer,
};
use super::hash_comparison::INDEXED_INPUT_BITS;

/// Selects the temporary owners for one side of the value comparison.
#[derive(Clone, Copy)]
pub enum Operand {
    /// The candidate kept throughout the second-table scan.
    First,
    /// The current comparison value, retired after one comparison.
    Second,
}

const RESULT: usize = 0;
const FIRST_BOX: usize = 1;
const SECOND_BOX: usize = 2;
const FIRST_STRING: usize = 3;
const SECOND_STRING: usize = 4;
const FIRST_HASH: usize = 5;
const SECOND_HASH: usize = 6;
const OWNER_COUNT: usize = 7;

/// Complete frame size, including owners, existing local spills and the native frame link.
pub const FRAME_BYTES: usize = 192 + OWNER_COUNT * GUARD_BYTES + 16;
const ARM_GUARDS: GuardedFrameOwners = GuardedFrameOwners::new(FrameOffset::new(192), OWNER_COUNT, FRAME_BYTES);
const X86_GUARDS: GuardedFrameOwners = GuardedFrameOwners::new(FrameOffset::new(0), OWNER_COUNT, FRAME_BYTES);

/// Selects the guard region without moving either target's PHP-visible locals.
fn guards(emitter: &impl Emitter) -> &'static GuardedFrameOwners {
    match emitter.arch() {
        Arch::AArch64 => &ARM_GUARDS,
        Arch::X86_64 => &X86_GUARDS,
    }
}

/// Acquires both inputs and opens empty guards for the result and comparison owners.
/// Existing hashes are retained. The guard adopts each indexed input's new hash projection.
pub fn emit_begin(emitter: &mut impl Emitter) {
    let active = guards(emitter);
    active.emit_publish_empty(emitter);
    let result = emitter.int_result_reg();
    let argument = emitter.int_arg_reg_name(0);
    for (operand, (slot, arm, x86)) in [(FIRST_HASH, 0, 8), (SECOND_HASH, 8, 16)].into_iter().enumerate() {
        let bit = INDEXED_INPUT_BITS[operand];
        let retain = format!("__rt_hash_selection_input_{operand}_retain");
        let ready = format!("__rt_hash_selection_input_{operand}_ready");
        emit_load_input(emitter, arm, x86);
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.emit_load_temporary_stack_slot("x9", 168);
                emitter.instruction(&format!("tbz x9, #{bit}, {retain}"));      // a hash needs only an additional owner
            }
            Arch::X86_64 => {
                emitter.load_at_offset("r10", 160);
                emitter.instruction(&format!("bt r10, {bit}"));                 // inspect the operand's physical representation
                emitter.instruction(&format!("jnc {retain}"));                  // retain the original table in the hash case
            }
        }
        emitter.emit_reg_move(argument, result);
        emitter.emit_call_label("__rt_array_to_hash");
        emitter.emit_jump(&ready);
        emitter.label(&retain);
        emitter.emit_call_label("__rt_incref");
        emit_load_input(emitter, arm, x86);
        emitter.label(&ready);
        match emitter.arch() {
            Arch::AArch64 => emitter.emit_store_to_sp(result, arm),
            Arch::X86_64 => emitter.store_at_offset(result, x86),
        }
        active.emit_save(emitter, slot);
    }
}

/// Loads an original input from the comparison frame into the native result register.
fn emit_load_input(emitter: &mut impl Emitter, arm: usize, x86: usize) {
    let result = emitter.int_result_reg();
    match emitter.arch() {
        Arch::AArch64 => emitter.emit_load_temporary_stack_slot(result, arm),
        Arch::X86_64 => emitter.load_at_offset(result, x86),
    }
}

/// Allocates an independent result with the first table's capacity and value-type summary.
pub fn emit_new_result(emitter: &mut impl Emitter) {
    use hash_layout::HeaderField::{Capacity, ValueType};
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.emit_load_temporary_stack_slot("x0", 0);
            hash_layout::emit_load_header_field(emitter, "x9", "x0", Capacity);
            hash_layout::emit_load_header_field(emitter, "x1", "x0", ValueType);
            emitter.instruction("mov x0, x9");                                  // pass the capacity after reading both fields
        }
        Arch::X86_64 => {
            emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                // recover the borrowed source hash
            hash_layout::emit_load_header_field(emitter, "rdi", "r10", Capacity);
            hash_layout::emit_load_header_field(emitter, "rsi", "r10", ValueType);
        }
    }
    emitter.emit_call_label("__rt_hash_new");
    guards(emitter).emit_save(emitter, RESULT);
}

/// Roots a new Mixed operand box before its string conversion can invoke PHP code.
pub fn emit_hold_box(emitter: &mut impl Emitter, operand: Operand) {
    let slot = match operand {
        Operand::First => FIRST_BOX,
        Operand::Second => SECOND_BOX,
    };
    guards(emitter).emit_save(emitter, slot);
}

/// Makes the first rendered value stable even if a later conversion resets the scratch arena.
pub fn emit_hold_first_string(emitter: &mut impl Emitter, ready: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbnz x15, {ready}"));                 // an already owned result needs no copy
            emitter.instruction(&format!("cbz x2, {ready}"));                   // an empty view reads no storage during comparison
        }
        Arch::X86_64 => {
            emitter.instruction("test r11d, r11d");                             // inspect the published string ownership bit
            emitter.instruction(&format!("jnz {ready}"));                       // keep the existing owned allocation
            emitter.instruction("test rdx, rdx");                               // does the borrowed view contain any bytes?
            emitter.instruction(&format!("jz {ready}"));                        // an empty view needs no backing copy
        }
    }
    emitter.emit_call_label("__rt_str_persist");
    emitter.label(ready);
    let (pointer, _) = emitter.string_result_regs();
    let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
    let offset = guards(emitter).owner_offset(FIRST_STRING);
    emitter.emit_store_to_address(pointer, stack, offset);
}

/// Stages an owned right-hand cast for release after the current comparison.
pub fn emit_hold_second_owner(emitter: &mut impl Emitter) {
    let offset = guards(emitter).owner_offset(SECOND_STRING);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("cmp x15, #0");                                 // distinguish an owned string from borrowed scratch
            emitter.instruction("csel x9, x1, xzr, ne");                        // take only the separately owned pointer
            emitter.emit_store_to_address("x9", "sp", offset);
        }
        Arch::X86_64 => {
            emitter.instruction("xor r10d, r10d");                              // borrowed storage leaves the owner slot empty
            emitter.instruction("test r11d, r11d");                             // inspect native cast ownership
            emitter.instruction("cmovne r10, rax");                             // take only the separately owned pointer
            emitter.emit_store_to_address("r10", "rsp", offset);
        }
    }
}

/// Releases a staged cast owner and its temporary Mixed cell exactly once.
pub fn emit_retire_operand(emitter: &mut impl Emitter, operand: Operand) {
    let (bytes, boxed) = match operand {
        Operand::First => (FIRST_STRING, FIRST_BOX),
        Operand::Second => (SECOND_STRING, SECOND_BOX),
    };
    let active = guards(emitter);
    active.emit_release(emitter, bytes);
    active.emit_release(emitter, boxed);
}

/// Acquires an independent value owner and publishes it in the growing result hash.
pub fn emit_insert_selected(emitter: &mut impl Emitter, string: &str, retain: &str, insert: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    let low = if arm { 48 } else { 56 };
    let tag = if arm { "x9" } else { "r10" };
    emitter.instruction(if arm { "ldr x9, [sp, #64]" } else { "mov r10, QWORD PTR [rbp - 72]" }); // classify the borrowed candidate before handing over a new owner
    emit_classify_for_copy(
        emitter, PayloadTagEncoding::Value, tag, if arm { "x10" } else { "r11" },
        string, retain, insert, true,
    );
    emitter.label(retain);
    emit_retain_staged_pointer(emitter, low);
    emitter.emit_jump(insert);
    emitter.label(string);
    emit_persist_staged_string(emitter, low, StringSlotStore::Separate);
    emitter.label(insert);
    if arm {
        emitter.instruction("ldr x0, [sp, #16]");                               // pass the current result table
        emitter.instruction("ldr x1, [sp, #32]");                               // pass the borrowed key pointer
        emitter.instruction("ldr x2, [sp, #40]");                               // pass the key length or integer sentinel
    } else {
        emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                   // pass the current result table
        emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                   // pass the borrowed key pointer
        emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                   // pass the key length or integer sentinel
    }
    HashPayloadSlots { low, reload_later: false }.emit_reload(emitter);
    emitter.emit_call_label("__rt_hash_set");
    guards(emitter).emit_save(emitter, RESULT);
    emitter.instruction(if arm { "str x0, [sp, #16]" } else { "mov QWORD PTR [rbp - 24], rax" }); // publish the result even if its backing storage grew
}

/// Releases the pinned inputs with the result still guarded, then transfers it to the caller.
pub fn emit_finish(emitter: &mut impl Emitter) {
    let active = guards(emitter);
    active.emit_release(emitter, SECOND_HASH);
    active.emit_release(emitter, FIRST_HASH);
    active.emit_detach(emitter);
}

/// Acquires a dereferenced key-set value and transfers it into the result hash.
/// The two key-set emitters stage the entry words at the same offsets on each architecture.
pub fn emit_insert_key_selection(emitter: &mut impl Emitter, retain: &str, insert: &str) {
    use crate::{ValueTag, REFCOUNTED_VALUE_TAGS, emit_compare_value_tag};

    let arm = emitter.arch() == Arch::AArch64;
    let (tag, low) = if arm { ("x9", 16) } else { ("r10", 56) };
    if arm {
        emitter.instruction("ldr x9, [sp, #32]");                               // inspect the staged value tag before copying
    } else {
        emitter.instruction("mov r10, QWORD PTR [rbp - 72]");                   // inspect the staged value tag before copying
    }
    for kind in [ValueTag::STRING, ValueTag::CALLABLE] {
        emit_compare_value_tag(emitter, tag, kind);
        if arm {
            emitter.instruction(&format!("b.eq {retain}"));                     // acquire the string or callable owner
        } else {
            emitter.instruction(&format!("je {retain}"));                       // acquire the string or callable owner
        }
    }
    let reference = format!("{retain}_reference");
    emit_compare_value_tag(emitter, tag, ValueTag::REFERENCE_CELL);
    if arm {
        emitter.instruction(&format!("b.eq {reference}"));                      // preserve the shared PHP reference set
    } else {
        emitter.instruction(&format!("je {reference}"));                        // preserve the shared PHP reference set
    }
    emit_compare_value_tag(emitter, tag, REFCOUNTED_VALUE_TAGS.first());
    if arm {
        emitter.instruction(&format!("b.lt {insert}"));                         // copy scalar payloads without retaining
    } else {
        emitter.instruction(&format!("jl {insert}"));                           // copy scalar payloads without retaining
    }
    emit_compare_value_tag(emitter, tag, REFCOUNTED_VALUE_TAGS.last());
    if arm {
        emitter.instruction(&format!("b.gt {insert}"));                         // other tags own no heap payload
    } else {
        emitter.instruction(&format!("jg {insert}"));                           // other tags own no heap payload
    }
    emitter.label(retain);
    emit_retain_staged_pointer(emitter, low);

    emitter.emit_jump(insert);
    emitter.label(&reference);
    let result = emitter.int_result_reg();
    if arm {
        emitter.emit_load_from_address(result, "sp", low);
    } else {
        emitter.load_at_offset(result, low);
    }
    emitter.emit_call_label("__rt_reference_cell_clone");
    if arm {
        emitter.emit_store_to_address(result, "sp", low);
    } else {
        emitter.store_at_offset(result, low);
    }

    emitter.label(insert);
    if arm {
        emitter.instruction("ldr x0, [sp, #64]");                               // pass the current result hash
        emitter.instruction("ldr x1, [sp, #0]");                                // pass the borrowed key low word
        emitter.instruction("ldr x2, [sp, #8]");                                // pass the key length or integer marker
    } else {
        emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                   // pass the current result hash
        emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                   // pass the borrowed key low word
        emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                   // pass the key length or integer marker
    }
    HashPayloadSlots { low, reload_later: false }.emit_reload(emitter);
    emitter.emit_call_label("__rt_hash_set");
    emitter.instruction(if arm { "str x0, [sp, #64]" } else { "mov QWORD PTR [rbp - 24], rax" }); // preserve a relocated result hash
}
