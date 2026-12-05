//! Purpose:
//! Retires temporary owner slots and transfers validated boxed object ownership.
//!
//! Called from:
//! - Compiler exception cleanup and native/eval ownership bridges.
//!
//! Key details:
//! - Acquisition precedes source retirement; PHP validation stays in the compiler.
//! - Result preservation and retirement of already-stacked owners remain one transaction.

use crate::{abi, Arch, Emitter};

/// Native frame slots for an ArrayAccess write whose callback borrows its key and value.
pub struct OffsetWriteOperands {
    /// Borrowed native receiver.
    pub receiver: usize,
    /// Owned boxed offset.
    pub key: usize,
    /// Owned boxed replacement value.
    pub value: usize,
}

impl OffsetWriteOperands {
    /// Links the owned operands, then materializes the three borrowed callback arguments.
    pub fn emit_borrow_for_write(&self, emitter: &mut impl Emitter) {
        use crate::owner_records::{self, RECORD_BYTES};

        let context = owner_records::Context {
            head: crate::exception_state::CALL_FRAME_CHAIN.symbol(),
            cleanup: "__rt_cleanup_call_operand_owner",
            visitor: "__rt_gc_operand_frame_owners",
        };
        for (slot, pushed) in [(self.value, 0), (self.key, RECORD_BYTES)] {
            let scratch = match emitter.arch() {
                Arch::AArch64 => {
                    emitter.instruction(&format!("add x11, sp, #{}", slot + pushed)); // address the setter slot below active owner records
                    "x11"
                }
                Arch::X86_64 => {
                    emitter.emit_frame_slot_address("r11", slot);
                    "r11"
                }
            };
            emitter.emit_reserve_temporary_stack(RECORD_BYTES);
            owner_records::publish_stack(emitter, scratch, 0, context);
        }
        self.emit_load(emitter, abi::int_arg_reg_name(emitter, 1), self.key, 2 * RECORD_BYTES);
        self.emit_load(emitter, abi::int_arg_reg_name(emitter, 0), self.receiver, 2 * RECORD_BYTES);
        self.emit_load(emitter, abi::int_arg_reg_name(emitter, 2), self.value, 2 * RECORD_BYTES);
    }

    /// Retires the boxed key and then the boxed value after the callback returns.
    pub fn emit_retire_after_write(&self, emitter: &mut impl Emitter) {
        use crate::owner_records::{self, RECORD_BYTES};

        let result = emitter.int_result_reg();
        for (slot, remaining) in [(self.key, RECORD_BYTES), (self.value, 0)] {
            let record = emitter.secondary_scratch_reg();
            emitter.comment("detach temporary call operand owner");
            emitter.emit_temporary_stack_address(record, 0);
            owner_records::unlink_record(emitter, crate::exception_state::CALL_FRAME_CHAIN.symbol());
            emitter.emit_release_temporary_stack(RECORD_BYTES);
            self.emit_load(emitter, result, slot, remaining);
            emitter.emit_call_label("__rt_decref_mixed");
        }
    }

    /// Loads a caller slot while accounting for the ARM64 stack-based owner records.
    fn emit_load(&self, emitter: &mut impl Emitter, register: &str, slot: usize, pushed: usize) {
        match emitter.arch() {
            Arch::AArch64 => emitter.emit_load_temporary_stack_slot(register, slot + pushed),
            Arch::X86_64 => emitter.load_at_offset(register, slot),
        }
    }
}

/// Retires the owner in the caller's top aligned stack slot while preserving the current result.
pub fn emit_retire_stacked_owner_preserving_result<E: Emitter>(
    emitter: &mut E,
    retire: impl FnOnce(&mut E),
) {
    let result = emitter.int_result_reg();
    emitter.emit_push_reg(result);
    emitter.emit_load_temporary_stack_slot(result, 16);
    retire(emitter);
    emitter.emit_pop_reg(result);
    emitter.emit_release_temporary_stack(16);
}

/// Retains a register-passed boxed argument that its callee consumes.
///
/// Outgoing argument registers are already materialized. Preserve the result register because it
/// is also the first AArch64 argument register, then give the selected box an independent owner
/// without disturbing the remaining call arguments.
pub fn emit_retain_consumed_register_argument(
    emitter: &mut impl Emitter,
    argument: &str,
) {
    emitter.comment("retain boxed argument consumed by intrinsic");
    let result = abi::int_result_reg(emitter);
    let preserve_result = argument != result;
    if preserve_result {
        abi::emit_push_reg(emitter, result);
        abi::emit_reg_move(emitter, result, argument);
    }
    if emitter.arch() == Arch::X86_64 {
        abi::emit_push_reg(emitter, "rcx");
    }
    abi::emit_call_label(emitter, "__rt_incref");
    if emitter.arch() == Arch::X86_64 {
        abi::emit_pop_reg(emitter, "rcx");
    }
    if preserve_result {
        abi::emit_pop_reg(emitter, result);
    }
}

/// Retains a stack-passed boxed argument that its callee consumes.
///
/// `offset` addresses the finalized outgoing overflow area before this helper's aligned result
/// spill. The spill therefore shifts the selected argument by one temporary stack slot.
pub fn emit_retain_consumed_stack_argument(emitter: &mut impl Emitter, offset: usize) {
    emitter.comment("retain boxed argument consumed by intrinsic");
    let result = abi::int_result_reg(emitter);
    abi::emit_push_reg(emitter, result);
    emitter.emit_load_temporary_stack_slot(result, offset + 16);
    if emitter.arch() == Arch::X86_64 {
        abi::emit_push_reg(emitter, "rcx");
    }
    abi::emit_call_label(emitter, "__rt_incref");
    if emitter.arch() == Arch::X86_64 {
        abi::emit_pop_reg(emitter, "rcx");
    }
    abi::emit_pop_reg(emitter, result);
}

/// Emits the non-escaping unary callback for a temporary owner slot on every native ABI.
pub fn emit_cleanup_call_operand_owner(emitter: &mut impl Emitter) {
    emit_owner_cleanup_entry(emitter, "__rt_cleanup_call_operand_owner", "__rt_decref_any");
    emit_owner_cleanup_entry(emitter, "__rt_cleanup_call_operand_descriptor", "__rt_callable_descriptor_release");
    emit_owner_cleanup_entry(emitter, "__rt_cleanup_call_reference_argument", "__rt_decref_any");
}

/// Emits one bounded cleanup entry with the release discipline of its owning slot.
fn emit_owner_cleanup_entry(emitter: &mut impl Emitter, label: &str, release: &str) {
    emitter.blank();
    emitter.label_global(label);
    abi::emit_frame_prologue(emitter, 16);
    let address = abi::secondary_scratch_reg(emitter);
    let result = abi::int_result_reg(emitter);
    abi::emit_reg_move(emitter, address, abi::int_arg_reg_name(emitter, 0));
    abi::emit_load_from_address(emitter, result, address, 0);
    abi::emit_store_zero_to_address(emitter, address, 0);
    crate::cleanup_preserve::emit_unary_cleanup_preserving_exception(emitter, release, result);
    abi::emit_frame_restore(emitter, 16);
    abi::emit_return(emitter);
}

/// Emits consuming conversions between validated Throwable boxes and native object owners.
pub fn emit_throwable_boxed_owners(emitter: &mut impl Emitter) {
    // -- detach a raw exception owner from an owned eval box --
    emitter.label_global("__rt_throwable_take_boxed");
    abi::emit_frame_prologue(emitter, 32);
    let result = abi::int_result_reg(emitter);
    abi::store_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_mixed_unbox");
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction("mov x0, x1"),                     // retain the raw object payload before consuming its box
        Arch::X86_64 => emitter.instruction("mov rax, rdi"),                    // retain the raw object payload before consuming its box
    }
    abi::emit_call_label(emitter, "__rt_incref");
    abi::store_at_offset(emitter, result, 16);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::load_at_offset(emitter, result, 16);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);

    // -- box a transferred native exception without retaining a second raw owner --
    emitter.label_global("__rt_throwable_box_owned");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, result, 8);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x1, x0");                                  // move the owned raw exception into the object payload
            crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::OBJECT); // box the validated object with the object tag
            emitter.instruction("mov x2, #0");                                  // objects have no second payload word
        }
        Arch::X86_64 => {
            emitter.instruction("mov rdi, rax");                                // move the owned raw exception into the object payload
            crate::emit_load_value_tag(emitter, "rax", crate::ValueTag::OBJECT); // box the validated object with the object tag
            emitter.instruction("xor esi, esi");                                // objects have no second payload word
        }
    }
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    abi::store_at_offset(emitter, result, 16);
    abi::load_at_offset(emitter, result, 8);
    abi::emit_call_label(emitter, "__rt_decref_any");
    abi::load_at_offset(emitter, result, 16);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}
