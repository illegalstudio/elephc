//! Purpose:
//! Owns the native argument graph during a PCNTL signal callback.
//!
//! Called from:
//! - The compiler's signal descriptor adapters.
//!
//! Key details:
//! - Each packed element takes an independent Mixed owner.
//! - A published unwind record keeps the boxed arguments live through invocation and result cleanup.

use crate::callables::argument_storage;
use crate::owner_records::{self, RECORD_BYTES};
use crate::values::{mixed_boxing::{self, TagWidth}, packed_slots};
use crate::{Arch, Emitter, ValueTag};

/// Owned temporary slots in the native callback frame.
pub struct CallbackArguments {
    signal: usize,
    array: usize,
    info: usize,
    boxed: usize,
}

impl CallbackArguments {
    /// Selects the existing ARM stack or x86 frame slots for the argument owners.
    pub fn for_target(emitter: &impl Emitter) -> Self {
        let frame_word = if emitter.arch() == Arch::AArch64 { 0 } else { 8 };
        Self {
            signal: 24 + frame_word,
            array: 32 + frame_word,
            info: 40 + frame_word,
            boxed: 48 + frame_word,
        }
    }

    /// Stages both arguments, exposes the vector to unwind, then discards the borrowed call's result.
    pub fn emit_call<E: Emitter>(
        &self,
        emitter: &mut E,
        cleanup: &str,
        build_info: impl FnOnce(&mut E),
        invoke: impl FnOnce(&mut E, &Self, &str),
    ) {
        self.emit_box_signal(emitter);
        build_info(emitter);
        self.emit_box_info(emitter);
        self.emit_pack(emitter);
        let address = match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction(&format!("add x11, sp, #{}", self.boxed));  // address the boxed owner before pushing its record
                "x11"
            }
            Arch::X86_64 => {
                emitter.emit_frame_slot_address("r11", self.boxed);
                "r11"
            }
        };
        owner_records::push_call_operand(emitter, address, false);
        invoke(emitter, self, cleanup);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!("cbz x0, {cleanup}")), // skip release for an absent result
            Arch::X86_64 => {
                emitter.instruction("test rax, rax");                           // test the optional result owner
                emitter.instruction(&format!("jz {cleanup}"));                  // skip release for an absent result
            }
        }
        emitter.emit_call_label("__rt_decref_any");
        emitter.label(cleanup);
        owner_records::pop_call_operand(emitter);
        self.emit_load(emitter, emitter.int_result_reg(), self.boxed);
        emitter.emit_call_label("__rt_decref_any");
    }

    /// Loads the boxed argument vector while its unwind record is active.
    pub fn emit_load_for_call(&self, emitter: &mut impl Emitter) {
        let boxed = match emitter.arch() {
            Arch::AArch64 => self.boxed + RECORD_BYTES,
            Arch::X86_64 => self.boxed,
        };
        self.emit_load(emitter, emitter.int_arg_reg_name(1), boxed);
    }

    /// Persists an independent box for the signal number already in the second incoming register.
    fn emit_box_signal(&self, emitter: &mut impl Emitter) {
        let width = match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction("mov x2, #0");                              // clear the unused high payload word
                TagWidth::Word64
            }
            Arch::X86_64 => {
                emitter.instruction("mov rdi, rsi");                            // pass the signal number as the low word
                emitter.instruction("xor esi, esi");                            // clear the unused high payload word
                TagWidth::Word32
            }
        };
        mixed_boxing::emit_tagged(emitter, ValueTag::INT, width);
        self.emit_store_result(emitter, self.signal);
    }

    /// Replaces the raw siginfo lease with the retaining box's independent owner.
    fn emit_box_info(&self, emitter: &mut impl Emitter) {
        self.emit_store_result(emitter, self.array);
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction("mov x1, x0");                              // pass the owned siginfo array pointer
                emitter.instruction("mov x2, #0");                              // clear the unused high payload word
                mixed_boxing::emit_tagged(emitter, ValueTag::ASSOC_ARRAY, TagWidth::Word64);
            }
            Arch::X86_64 => mixed_boxing::emit_scalar_with_width(emitter, ValueTag::ASSOC_ARRAY, TagWidth::Word32),
        }
        self.emit_store_result(emitter, self.info);
        self.emit_load(emitter, emitter.int_result_reg(), self.array);
        emitter.emit_call_label("__rt_decref_any");
    }

    /// Transfers the two staged cells into their owning packed argument vector.
    fn emit_pack(&self, emitter: &mut impl Emitter) {
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction("mov x0, #2");                              // reserve exactly two callback elements
                packed_slots::emit_array_new_word_slot_width(emitter);
            }
            Arch::X86_64 => {
                emitter.instruction("mov edi, 2");                              // reserve exactly two callback elements
                packed_slots::emit_load_slot_width(emitter, "esi", packed_slots::PackedSlotWidth::Word);
            }
        }
        emitter.emit_call_label("__rt_array_new");
        emitter.emit_reg_move(emitter.int_arg_reg_name(0), emitter.int_result_reg());
        self.emit_load(emitter, emitter.int_arg_reg_name(1), self.signal);
        argument_storage::emit_append_owned_cell(emitter, self.array, self.signal);
        self.emit_load(emitter, emitter.int_arg_reg_name(0), self.array);
        self.emit_load(emitter, emitter.int_arg_reg_name(1), self.info);
        argument_storage::emit_append_owned_cell(emitter, self.array, self.info);
        argument_storage::emit_box_arguments(emitter, self.array, self.boxed);
    }

    /// Reloads a native argument slot from the active frame.
    fn emit_load(&self, emitter: &mut impl Emitter, register: &str, slot: usize) {
        match emitter.arch() {
            Arch::AArch64 => emitter.emit_load_temporary_stack_slot(register, slot),
            Arch::X86_64 => emitter.load_at_offset(register, slot),
        }
    }

    /// Publishes an owner before a later call can clobber the native result register.
    fn emit_store_result(&self, emitter: &mut impl Emitter, slot: usize) {
        let result = emitter.int_result_reg();
        match emitter.arch() {
            Arch::AArch64 => emitter.emit_store_to_sp(result, slot),
            Arch::X86_64 => emitter.store_at_offset(result, slot),
        }
    }
}
