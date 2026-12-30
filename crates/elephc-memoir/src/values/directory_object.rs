//! Purpose:
//! Owns the native Directory object's declared slots and boxed result transfer.
//!
//! Called from:
//! - Compiler directory object construction, method validation and failure lowering.
//!
//! Key details:
//! - PHP policy selects classes and diagnostics; these helpers own physical heap storage.

use crate::{Emitter, ValueTag, layout, portable::Asm};

/// The first declared property is the persisted path pair.
pub const PATH_SLOT: usize = layout::object_declared_slot_offset(0);
/// The second declared property owns the resource box.
pub const HANDLE_SLOT: usize = layout::object_declared_slot_offset(1);
/// The payload has a class id and two declared slots.
pub const OBJECT_SIZE: i64 = layout::object_declared_slot_offset(2) as i64;

/// Allocates the object with its class id and one owned object handle.
pub fn emit_allocate(a: &mut Asm<'_, impl Emitter>, class_symbol: &str) {
    a.li(a.ret, OBJECT_SIZE);
    super::object_storage::emit_allocate_object(a.e);
    let class = a.t[0];
    a.e.emit_load_symbol_to_reg(class, class_symbol, 0);
    super::object_storage::emit_store_class_id(a.e, class, a.ret);
}

/// Transfers the staged object's lease into a newly allocated Mixed cell without retaining it.
pub fn emit_box_owned_object(a: &mut Asm<'_, impl Emitter>, object_slot: usize) {
    a.li(a.ret, layout::MIXED_CELL_SIZE as i64);
    crate::heap_alloc::emit_fresh_with_kind(a.e, layout::MIXED_KIND);
    let scratch = a.t[0];
    crate::emit_load_value_tag(a.e, scratch, ValueTag::OBJECT);
    a.store_word(scratch, a.ret, 0);
    a.load(scratch, object_slot);
    a.store_word(scratch, a.ret, 8);
    a.li(scratch, 0);
    a.store_word(scratch, a.ret, 16);
}

/// Installs the owned path's pointer and length in the first declared slot.
pub fn emit_store_path(emitter: &mut impl Emitter, object: &str, pointer: &str, length: &str) {
    emitter.emit_store_to_address(pointer, object, PATH_SLOT);
    emitter.emit_store_to_address(length, object, PATH_SLOT + 8);
}

/// Moves an owned resource box into the handle slot, clearing its metadata word.
pub fn emit_store_handle(emitter: &mut impl Emitter, object: &str, handle: &str) {
    emitter.emit_store_to_address(handle, object, HANDLE_SLOT);
    emitter.emit_store_zero_to_address(object, HANDLE_SLOT + 8);
}

/// Borrows the resource box from the handle slot.
pub fn emit_load_handle(emitter: &mut impl Emitter, object: &str, destination: &str) {
    emitter.emit_load_from_address(destination, object, HANDLE_SLOT);
}

/// Borrows the initialization marker of the handle slot.
pub fn emit_load_handle_metadata(emitter: &mut impl Emitter, object: &str, destination: &str) {
    emitter.emit_load_from_address(destination, object, HANDLE_SLOT + 8);
}
