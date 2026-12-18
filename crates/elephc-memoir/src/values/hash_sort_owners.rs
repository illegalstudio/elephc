//! Purpose:
//! Owns the native frame slots and temporary key boxes of a hash sort callback.
//!
//! Called from:
//! - Native hash sort entry points and their per-comparison callback emitters.
//!
//! Key details:
//! - The entry frame holds the two owners across nested calls and exception unwinding.
//! - AArch64 keeps their address in a callee-saved register. x86-64 relays it through
//!   the engine and comparison frames because the callback may clobber scratch registers.

use crate::{Arch, Emitter, FrameOffset, RecordOffset, ValueTag, abi, frame_owners, hash_layout};

/// Frame space for the sort entry's bookkeeping and exception handler.
pub const FRAME_BYTES: usize = crate::layout::TRY_HANDLER_SLOT_SIZE + 96;
/// Location of the sort entry's exception handler.
pub const HANDLER: FrameOffset = FrameOffset::new(FRAME_BYTES - 16);
/// Hash table saved across the preliminary allocation.
pub const TABLE: usize = 8;
/// Native order buffer used while merging one pass.
pub const ORDER_BUFFER: usize = 16;
/// Saved exception from before the sort.
pub const PREVIOUS: FrameOffset = FrameOffset::new(24);
/// Exception raised by the current comparator.
pub const PENDING: FrameOffset = FrameOffset::new(32);
/// Caller value of the comparator register.
pub const SAVED_CALLBACK: usize = 40;
/// Caller value of the capture environment register.
pub const SAVED_ENVIRONMENT: usize = 48;

const KEY_FRAME_OFFSETS: [FrameOffset; 2] = [FrameOffset::new(64), FrameOffset::new(56)];
const KEY_RECORD_OFFSETS: [RecordOffset; 2] = [RecordOffset::new(0), RecordOffset::new(8)];
const SAVED_KEY_ADDRESS: usize = 72;
const ARM_KEY_ADDRESS: &str = "x21";
const X86_ENGINE_KEY_ADDRESS: usize = 120;
const X86_COMPARISON_KEY_ADDRESS: usize = 56;

/// Initializes both owner slots and installs the AArch64 entry-frame pointer.
pub fn emit_initialize_keys(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emitter.store_at_offset(ARM_KEY_ADDRESS, SAVED_KEY_ADDRESS);
        emitter.emit_frame_slot_address(ARM_KEY_ADDRESS, KEY_FRAME_OFFSETS[0].bytes());
    }
    let result = emitter.int_result_reg();
    emitter.emit_load_int_immediate(result, 0);
    for offset in KEY_FRAME_OFFSETS {
        emitter.store_at_offset(result, offset.bytes());
    }
}

/// Supplies the x86-64 engine with the address of the entry's owners.
pub fn emit_pass_keys_to_engine(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        let address = abi::int_arg_reg_name(emitter, 3);
        emitter.emit_frame_slot_address(address, KEY_FRAME_OFFSETS[0].bytes());
    }
}

/// Saves the incoming address inside the x86-64 engine frame.
pub fn emit_save_engine_key_address(emitter: &mut impl Emitter) {
    let address = abi::int_arg_reg_name(emitter, 3);
    emitter.store_at_offset(address, X86_ENGINE_KEY_ADDRESS);
}

/// Reloads the address as the fourth argument of the x86-64 comparison.
pub fn emit_forward_engine_key_address(emitter: &mut impl Emitter) {
    let address = abi::int_arg_reg_name(emitter, 3);
    emitter.load_at_offset(address, X86_ENGINE_KEY_ADDRESS);
}

/// Restores the caller's AArch64 owner-address register.
pub fn emit_restore_key_address(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emitter.load_at_offset(ARM_KEY_ADDRESS, SAVED_KEY_ADDRESS);
    }
}

/// Retires boxes left by an interrupted comparison before unwinding the entry.
pub fn emit_retire_interrupted_keys(emitter: &mut impl Emitter) {
    for offset in KEY_FRAME_OFFSETS {
        frame_owners::emit_release(emitter, offset, "__rt_decref_mixed");
    }
    emit_restore_key_address(emitter);
}

/// Boxes two hash keys, publishes each owner, lends them to the comparator, and retires them.
///
/// The first argument initially holds the left entry. `load_right` supplies the right entry
/// in that register. `compare` receives the boxes in the first two argument registers and
/// returns the signed order in the native result register. An enclosing handler retires the
/// entry-frame owners if the comparison throws.
pub fn emit_with_boxed_keys<E: Emitter>(
    emitter: &mut E,
    load_right: impl FnOnce(&mut E),
    compare: impl FnOnce(&mut E),
) {
    let left = abi::int_arg_reg_name(emitter, 0);
    let right = abi::int_arg_reg_name(emitter, 1);
    let result = emitter.int_result_reg();
    if emitter.arch() == Arch::X86_64 {
        let address = abi::int_arg_reg_name(emitter, 3);
        emitter.store_at_offset(address, X86_COMPARISON_KEY_ADDRESS);
    }
    emit_box_key(emitter);
    let address = emit_load_key_address(emitter);
    emitter.emit_store_to_address(result, address, KEY_RECORD_OFFSETS[0].bytes());
    load_right(emitter);
    emit_box_key(emitter);
    let address = emit_load_key_address(emitter);
    emitter.emit_store_to_address(result, address, KEY_RECORD_OFFSETS[1].bytes());
    emitter.emit_reg_move(right, result);
    emitter.emit_load_from_address(left, address, KEY_RECORD_OFFSETS[0].bytes());
    compare(emitter);

    let order_slot = match emitter.arch() {
        Arch::AArch64 => 24,
        Arch::X86_64 => 48,
    };
    emitter.store_at_offset(result, order_slot);
    for offset in KEY_RECORD_OFFSETS {
        let address = emit_load_key_address(emitter);
        frame_owners::emit_take_addressed(emitter, address, offset);
        emitter.emit_call_label("__rt_decref_mixed");
    }
    emitter.load_at_offset(result, order_slot);
}

/// Gets the entry owner record through the platform's stable address carrier.
fn emit_load_key_address(emitter: &mut impl Emitter) -> &'static str {
    match emitter.arch() {
        Arch::AArch64 => ARM_KEY_ADDRESS,
        Arch::X86_64 => {
            emitter.load_at_offset("r10", X86_COMPARISON_KEY_ADDRESS);
            "r10"
        }
    }
}

/// Boxes the entry key as an integer or copies its string bytes into a new Mixed cell.
fn emit_box_key(emitter: &mut impl Emitter) {
    use hash_layout::{EntryField, emit_load_entry_field};
    match emitter.arch() {
        Arch::AArch64 => {
            emit_load_entry_field(emitter, "x1", "x0", EntryField::KeyLow);
            emit_load_entry_field(emitter, "x2", "x0", EntryField::KeyHigh);
            crate::emit_load_value_tag(emitter, "x0", ValueTag::STRING);
            emitter.instruction("cmn x2, #1");                                  // recognize the integer-key sentinel
            emitter.instruction("csel x0, xzr, x0, eq");                        // keep the string tag only for byte keys
        }
        Arch::X86_64 => {
            emit_load_entry_field(emitter, "rsi", "rdi", EntryField::KeyHigh);
            emit_load_entry_field(emitter, "rdi", "rdi", EntryField::KeyLow);
            crate::emit_load_value_tag(emitter, "eax", ValueTag::STRING);
            crate::emit_load_value_tag(emitter, "r10d", ValueTag::INT);
            emitter.instruction("cmp rsi, -1");                                 // recognize the integer-key sentinel
            emitter.instruction("cmove rax, r10");                              // keep the string tag only for byte keys
        }
    }
    emitter.emit_call_label("__rt_mixed_from_value");
}
