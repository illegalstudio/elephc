//! Purpose:
//! Owns the hash operands, comparison strings and output during associative set operations.
//!
//! Called from:
//! - Native array_diff_assoc and array_intersect_assoc assembly emission.
//!
//! Key details:
//! - Each cast consumes its box even if user code throws.
//! - Inputs and the partial result remain rooted across both casts and any cleanup.

use super::mixed_transfer::{self, ResultShape};
use crate::{Arch, Emitter, FrameOffset, activation_records::GUARD_BYTES, guarded_owners::GuardedFrameOwners};

/// Flags in the third native argument indicating which inputs need an indexed-to-hash projection.
pub const INDEXED_INPUT_BITS: [u8; 2] = [1, 2];

const OUTPUT: usize = 2;
const LEFT_STRING: usize = 3;
const RIGHT_STRING: usize = 4;
const SLOT_COUNT: usize = 5;

/// Owns the live heap values in one associative comparison call.
pub struct HashComparisonOwners(GuardedFrameOwners);

impl HashComparisonOwners {
    /// Stack space preceding the caller's ordinary spills.
    pub const BYTES: usize = GUARD_BYTES * SLOT_COUNT;

    /// Reserves owner records at the start of the caller's fixed native frame.
    pub const fn new(frame_bytes: usize) -> Self {
        Self(GuardedFrameOwners::new(FrameOffset::new(0), SLOT_COUNT, frame_bytes))
    }

    /// Publishes an empty owner array before either input is acquired.
    pub fn emit_begin(&self, emitter: &mut impl Emitter) {
        self.0.emit_publish_empty(emitter);
    }

    /// Roots an input hash or adopts the owned hash projection of an indexed input.
    pub fn emit_acquire_input(
        &self, emitter: &mut impl Emitter, operand: usize, input: usize, flags: usize,
    ) {
        let result = emitter.int_result_reg();
        let source = emitter.int_arg_reg_name(0);
        let flag_register = emitter.secondary_scratch_reg();
        let bit = INDEXED_INPUT_BITS[operand];
        let keep = format!("__rt_assoc_input_{operand}_retain");
        let save = format!("__rt_assoc_input_{operand}_save");
        emitter.emit_load_temporary_stack_slot(source, input);
        emitter.emit_load_temporary_stack_slot(flag_register, flags);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("tbz {flag_register}, #{bit}, {keep}")), // retain an existing hash
            Arch::X86_64 => {
                emitter.instruction(&format!("bt {flag_register}, {bit}"));      // inspect this input's representation
                emitter.instruction(&format!("jnc {keep}"));                    // retain an existing hash
            }
        }
        emitter.emit_call_label("__rt_array_to_hash");
        emitter.emit_jump(&save);
        emitter.label(&keep);
        emitter.emit_load_temporary_stack_slot(result, input);
        emitter.emit_call_label("__rt_incref");
        emitter.emit_load_temporary_stack_slot(result, input);
        emitter.label(&save);
        self.0.emit_save(emitter, operand);
    }

    /// Borrows a rooted input hash for lookup.
    pub fn emit_load_input(&self, emitter: &mut impl Emitter, operand: usize, destination: &str) {
        emitter.emit_load_temporary_stack_slot(destination, self.0.owner_offset(operand));
    }

    /// Adopts the result hash before running a cast that can call user code.
    pub fn emit_save_output(&self, emitter: &mut impl Emitter) {
        self.0.emit_save(emitter, OUTPUT);
    }

    /// Borrows the output hash for insertion.
    pub fn emit_load_output(&self, emitter: &mut impl Emitter) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), self.0.owner_offset(OUTPUT));
    }

    /// Consumes a box and roots its independently owned string through the second conversion.
    pub fn emit_cast_operand<E: Emitter>(
        &self, emitter: &mut E, operand: usize, length: usize, make_owned: impl FnOnce(&mut E),
    ) {
        let result = emitter.int_result_reg();
        mixed_transfer::emit_convert_owned_box(emitter, ResultShape::String, |emitter| {
            emitter.emit_reg_move(emitter.int_arg_reg_name(0), result);
            emitter.emit_call_label("__rt_mixed_cast_string");
            make_owned(emitter);
        });
        let (pointer, length_reg) = emitter.string_result_regs();
        emitter.emit_store_to_sp(length_reg, length);
        emitter.emit_reg_move(result, pointer);
        self.0.emit_save(emitter, LEFT_STRING + operand);
    }

    /// Passes both strings to the byte comparator and retires them after comparison.
    pub fn emit_compare(&self, emitter: &mut impl Emitter, lengths: [usize; 2], equal: usize) {
        let slot_registers = match emitter.arch() {
            Arch::AArch64 => ["x1", "x2", "x3", "x4"],
            Arch::X86_64 => ["rdi", "rsi", "rdx", "rcx"],
        };
        let offsets = [self.0.owner_offset(LEFT_STRING), lengths[0], self.0.owner_offset(RIGHT_STRING), lengths[1]];
        for (reg, offset) in slot_registers.into_iter().zip(offsets) {
            emitter.emit_load_temporary_stack_slot(reg, offset);
        }
        emitter.emit_call_label("__rt_str_eq");
        let result = emitter.int_result_reg();
        emitter.emit_store_to_sp(result, equal);
        self.0.emit_release(emitter, RIGHT_STRING);
        self.0.emit_release(emitter, LEFT_STRING);
        emitter.emit_load_temporary_stack_slot(result, equal);
    }

    /// Releases the inputs with the result still rooted, then transfers it to the caller.
    pub fn emit_finish(&self, emitter: &mut impl Emitter, transfer: usize) {
        self.0.emit_release(emitter, 1);
        self.0.emit_release(emitter, 0);
        let result = emitter.int_result_reg();
        emitter.emit_load_temporary_stack_slot(result, self.0.owner_offset(OUTPUT));
        emitter.emit_store_to_sp(result, transfer);
        self.0.emit_detach(emitter);
        emitter.emit_load_temporary_stack_slot(result, transfer);
    }
}
