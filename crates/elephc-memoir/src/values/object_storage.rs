//! Purpose:
//! Allocates an object payload and exposes the physical declared-slot initializer.
//!
//! Called from:
//! - Compiler object, compact Throwable and boxed-clone emitters.
//!
//! Key details:
//! - The caller determines size, class id, reference bindings and property defaults.
//! - The allocated payload has one owner and an assigned native object handle.

use crate::layout::object_declared_slot_offset;
use crate::{Arch, Emitter, HeapKind};

/// Loads the class id from a borrowed native object.
pub fn emit_load_class_id(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    object: &str,
) {
    emitter.emit_load_from_address(destination, object, 0);
}

/// Stores the class id in a freshly allocated native object.
pub fn emit_store_class_id(
    emitter: &mut impl crate::TargetAbi,
    source: &str,
    object: &str,
) {
    emitter.emit_store_to_address(source, object, 0);
}

/// Forms the address of the dynamic-property hash owner after the declared slots.
pub fn emit_dynamic_hash_address(
    emitter: &mut impl Emitter,
    destination: &str,
    object: &str,
    declared_slots: usize,
) {
    let offset = object_declared_slot_offset(declared_slots);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("add {destination}, {object}, #{offset}")); // select the dynamic-property hash owner after declared storage
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("lea {destination}, [{object} + {offset}]")); // select the dynamic-property hash owner after declared storage
        }
    }
}

/// Loads the dynamic-property hash stored after the declared slots.
pub fn emit_load_dynamic_hash(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    object: &str,
    declared_slots: usize,
) {
    emitter.emit_load_from_address(
        destination,
        object,
        object_declared_slot_offset(declared_slots),
    );
}

/// Stores the dynamic-property hash after the declared slots.
pub fn emit_store_dynamic_hash(
    emitter: &mut impl crate::TargetAbi,
    source: &str,
    object: &str,
    declared_slots: usize,
) {
    emitter.emit_store_to_address(
        source,
        object,
        object_declared_slot_offset(declared_slots),
    );
}

/// Publishes the new owner at a resolved dynamic-property hash slot.
pub fn emit_publish_dynamic_hash(emitter: &mut impl crate::TargetAbi, slot: &str, owner: &str) {
    emitter.emit_store_to_address(owner, slot, 0);
}

/// Forms the address of a declared property slot selected by its metadata byte offset.
pub fn emit_slot_address(
    emitter: &mut impl Emitter,
    destination: &str,
    object: &str,
    byte_offset: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("add {destination}, {object}, {byte_offset}")); // select the declared-property slot by its checked metadata offset
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("lea {destination}, [{object} + {byte_offset}]")); // select the declared-property slot by its checked metadata offset
        }
    }
}

/// Forms the address of a declared property slot selected by its checked slot index.
///
/// `destination` must not alias `object`; it may alias `index`.
pub fn emit_indexed_slot_address(
    emitter: &mut impl Emitter,
    destination: &str,
    object: &str,
    index: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("lsl {destination}, {index}, #4"));    // scale the declared-property index to its two-word slot
            emitter.instruction(&format!("add {destination}, {destination}, #8")); // skip the object's leading class-id word
            emitter.instruction(&format!("add {destination}, {object}, {destination}")); // select the declared-property slot
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {destination}, {index}"));        // copy the checked declared-property index
            emitter.instruction(&format!("shl {destination}, 4"));              // scale it to its two-word slot
            emitter.instruction(&format!("lea {destination}, [{object} + {destination} + 8]")); // skip the class-id word and select the slot
        }
    }
}

/// Converts a checked declared-slot byte offset into its ownership tag index in place.
fn emit_declared_slot_index(emitter: &mut impl Emitter, offset: &str) {
    let prefix = object_declared_slot_offset(0);
    let stride_shift = (object_declared_slot_offset(1) - prefix).trailing_zeros();
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("sub {offset}, {offset}, #{prefix}"));     // exclude the leading class identifier
        emitter.instruction(&format!("lsr {offset}, {offset}, #{stride_shift}")); // select the physical property tag index
    } else {
        emitter.instruction(&format!("sub {offset}, {prefix}"));                // exclude the leading class identifier
        emitter.instruction(&format!("shr {offset}, {stride_shift}"));          // select the physical property tag index
    }
}

/// Reads the native ownership tag for a checked declared-slot byte offset.
/// The byte offset is consumed as scratch. The destination may alias the tag table.
pub fn emit_load_declared_slot_owner_tag(
    emitter: &mut impl Emitter, destination: &str, table: &str, offset: &str,
) {
    emit_declared_slot_index(emitter, offset);
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("ldrb {destination}, [{table}, {offset}]")); // load the declared-slot ownership byte
    } else {
        emitter.instruction(&format!("movzx {destination}, BYTE PTR [{table} + {offset}]")); // load the declared-slot ownership byte
    }
}

/// Loads the low word of an object slot selected by a checked register offset.
pub fn emit_load_offset_word(emitter: &mut impl Emitter, destination: &str, object: &str, offset: &str) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("ldr {destination}, [{object}, {offset}]")); // load the selected native object slot
    } else {
        emitter.instruction(&format!("mov {destination}, QWORD PTR [{object} + {offset}]")); // load the selected native object slot
    }
}

/// Loads the low payload word from an already selected declared property slot.
pub fn emit_load_slot_low(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    slot: &str,
) {
    emitter.emit_load_from_address(destination, slot, 0);
}

/// Loads the high payload word from an already selected declared property slot.
pub fn emit_load_slot_high(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    slot: &str,
) {
    emitter.emit_load_from_address(destination, slot, 8);
}

/// Stores the low payload word into an already selected declared property slot.
pub fn emit_store_slot_low(
    emitter: &mut impl crate::TargetAbi,
    source: &str,
    slot: &str,
) {
    emitter.emit_store_to_address(source, slot, 0);
}

/// Stores the high payload word into an already selected declared property slot.
pub fn emit_store_slot_high(
    emitter: &mut impl crate::TargetAbi,
    source: &str,
    slot: &str,
) {
    emitter.emit_store_to_address(source, slot, 8);
}

/// Clears the high payload word in an already selected declared property slot.
pub fn emit_clear_slot_high(emitter: &mut impl crate::TargetAbi, slot: &str) {
    emitter.emit_store_zero_to_address(slot, 8);
}

/// Emits a C entry that projects the class id of a live borrowed native object.
pub fn emit_c_class_id(emitter: &mut impl Emitter) {
    let symbol = emitter.extern_symbol("elephc_phpext_native_object_class_id");
    emitter.label_global(&symbol);
    emitter.emit_load_from_address(emitter.int_result_reg(), emitter.int_arg_reg_name(0), 0);
    emitter.emit_return();
}

/// Computes payload bytes from the declared slots and optional trailing owner and metadata words.
pub const fn declared_object_bytes(properties: usize, dynamic_hash: bool, creation_line: bool) -> usize {
    object_declared_slot_offset(properties) + (dynamic_hash as usize + creation_line as usize) * 8
}

/// Loads an object payload size derived from its declared and trailing storage.
pub fn emit_load_declared_object_bytes(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    properties: usize,
    dynamic_hash: bool,
    creation_line: bool,
) {
    emitter.emit_load_int_immediate(
        destination,
        declared_object_bytes(properties, dynamic_hash, creation_line) as i64,
    );
}

/// Allocates an ordinary object with the requested size in the native integer-result register.
pub fn emit_allocate_object(emitter: &mut impl Emitter) {
    emit_allocate_with_handle(emitter, crate::layout::OBJECT_KIND);
}

/// Allocates a compact Throwable with the requested size in the native integer-result register.
pub(super) fn emit_allocate_throwable(emitter: &mut impl Emitter) {
    emit_allocate_with_handle(emitter, crate::layout::THROWABLE_KIND);
}

/// Allocates a compact Throwable through the x86-64 cold-path instruction form.
pub(super) fn emit_allocate_throwable_x86_64(emitter: &mut impl Emitter) {
    crate::heap_alloc::emit_fresh_with_kind(emitter, crate::layout::THROWABLE_KIND);
    crate::object_handles::emit_acquire_object_handle(emitter);
}

/// Stamps the supplied heap kind before binding the allocation to a native object handle.
fn emit_allocate_with_handle(emitter: &mut impl Emitter, heap_kind: HeapKind) {
    crate::heap_alloc::emit_fresh_with_kind(emitter, heap_kind);
    crate::object_handles::emit_acquire_object_handle(emitter);
}

/// Zeroes consecutive two-word declared slots after the class-id word.
pub fn emit_zero_declared_slots(emitter: &mut impl Emitter, object: &str, count: usize) {
    for index in 0..count {
        let offset = object_declared_slot_offset(index);
        emitter.emit_store_zero_to_address(object, offset);
        emitter.emit_store_zero_to_address(object, offset + 8);
    }
}

/// Loads the final payload word from an object whose total payload size is already known.
pub fn emit_load_trailing_word(
    emitter: &mut impl Emitter,
    object: &str,
    payload_size: &str,
    destination: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emit_trailing_word_offset(emitter, payload_size);
            emit_load_offset_word(emitter, destination, object, payload_size);
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {destination}, QWORD PTR [{object} + {payload_size} - 8]")); // load the trailing object owner
        }
    }
}

/// Converts the total payload size to the offset of its last word in place.
pub(crate) fn emit_trailing_word_offset(emitter: &mut impl Emitter, payload_size: &str) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("sub {payload_size}, {payload_size}, #8")); // locate the final owned payload word
    } else {
        emitter.instruction(&format!("sub {payload_size}, 8"));                 // locate the final owned payload word
    }
}

/// Loads the final object word while leaving its computed offset available in the size register.
pub fn emit_load_trailing_word_with_offset(
    emitter: &mut impl Emitter, object: &str, payload_size: &str, destination: &str,
) {
    emit_trailing_word_offset(emitter, payload_size);
    emit_load_offset_word(emitter, destination, object, payload_size);
}

/// Initializes the frame-pointer-relative slot that owns a fallible raw object construction.
///
/// The offset is measured below `x29` on AArch64 and below `rbp` on x86_64. It is
/// not an SP-relative displacement, even when the caller documents its frame via SP.
pub fn emit_begin_object_construction(emitter: &mut impl Emitter, owner_offset: usize) {
    emitter.emit_store_zero_to_local_slot(owner_offset);
}

/// Publishes the newly allocated raw object in its frame-pointer-relative rollback slot.
pub fn emit_record_object_construction(emitter: &mut impl Emitter, owner_offset: usize) {
    let object = emitter.int_result_reg();
    emitter.store_at_offset(object, owner_offset);
}

/// Transfers a successfully boxed object's raw allocation owner into the Mixed result.
pub fn emit_commit_object_construction(emitter: &mut impl Emitter, owner_offset: usize) {
    let result = emitter.int_result_reg();
    emitter.emit_push_reg(result);
    emitter.load_at_offset(result, owner_offset);
    emitter.emit_store_zero_to_local_slot(owner_offset);
    emitter.emit_call_label("__rt_decref_object");
    emitter.emit_pop_reg(result);
}

/// Retires a partially populated object and all children retained in its initialized slots.
pub fn emit_rollback_object_construction(
    emitter: &mut impl Emitter,
    owner_offset: usize,
    done_label: &str,
) {
    let object = emitter.int_result_reg();
    emitter.load_at_offset(object, owner_offset);
    emitter.emit_branch_if_int_result_zero(done_label);
    emitter.emit_store_zero_to_local_slot(owner_offset);
    emitter.emit_call_label("__rt_decref_object");
    emitter.label(done_label);
}
