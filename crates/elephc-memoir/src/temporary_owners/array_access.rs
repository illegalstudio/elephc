//! Purpose:
//! Publishes and retires the native owners that span ArrayAccess callbacks.
//!
//! Called from:
//! - The compiler's boxed offset getter, setter and unset emitters.
//!
//! Key details:
//! - PHP methods borrow boxed arguments. The helper owns and retires them.
//! - An unset receiver stays retained while callbacks can change the source slot.

use crate::guarded_owners::FrameOwnerGuard;
use crate::owner_records::{self, RECORD_BYTES};
use crate::{Arch, Emitter};

/// Native frame slots for an ArrayAccess getter that borrows its boxed key.
pub struct OffsetReadOperands {
    /// Receiver slot, reused for the owned callback result after dispatch.
    pub receiver: usize,
    /// Slot for the newly boxed key.
    pub key: usize,
}

impl OffsetReadOperands {
    /// Stages the boxed key, calls the selected getter and retires the key with the result held.
    pub fn emit_call<E: Emitter>(&self, emitter: &mut E, call: impl FnOnce(&mut E, usize)) {
        let result = emitter.int_result_reg();
        emit_store(emitter, result, self.key, 0);
        emit_publish(emitter, self.key, 0);
        emit_load_arguments(emitter, self.receiver, self.key, RECORD_BYTES);
        call(emitter, RECORD_BYTES);
        emit_store(emitter, result, self.receiver, RECORD_BYTES);
        emit_detach(emitter);
        emit_release(emitter, self.key, 0, "__rt_decref_mixed");
        emit_load(emitter, result, self.receiver, 0);
    }
}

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
    /// Stages both operands, dispatches the borrowing setter and retires the key before the value.
    pub fn emit_call<E: Emitter>(&self, emitter: &mut E, call: impl FnOnce(&mut E)) {
        emit_store(emitter, emitter.int_result_reg(), self.key, 0);
        emit_publish(emitter, self.value, 0);
        emit_publish(emitter, self.key, RECORD_BYTES);
        emit_load_arguments(emitter, self.receiver, self.key, 2 * RECORD_BYTES);
        emit_load(emitter, emitter.int_arg_reg_name(2), self.value, 2 * RECORD_BYTES);
        call(emitter);
        emit_detach(emitter);
        emit_release(emitter, self.key, RECORD_BYTES, "__rt_decref_mixed");
        emit_detach(emitter);
        self.emit_release_value(emitter);
    }

    /// Retires the boxed write value when it was borrowed or rejected.
    pub fn emit_release_value(&self, emitter: &mut impl Emitter) {
        emit_release(emitter, self.value, 0, "__rt_decref_mixed");
    }

    /// Publishes an independent owner in the existing reference and retires its displaced child.
    pub fn emit_replace_reference_value(&self, emitter: &mut impl Emitter) {
        let register = match emitter.arch() {
            Arch::AArch64 => "x1",
            Arch::X86_64 => "rdi",
        };
        emit_load(emitter, register, self.value, 0);
        emitter.emit_call_label("__rt_reference_replace");
        emitter.emit_call_label("__rt_decref_any");
    }
}

/// Owns the offset and retained receiver in the native offset-unset frame.
pub struct OffsetUnsetOperands {
    receiver: usize,
    key: usize,
    method: usize,
}

impl OffsetUnsetOperands {
    const KEY_GUARD: FrameOwnerGuard = FrameOwnerGuard::new(32, 64);
    const RECEIVER_GUARD: FrameOwnerGuard = FrameOwnerGuard::new(64, 96);

    /// Selects the incoming receiver, offset and method slots in the existing native frame.
    pub fn for_target(emitter: &impl Emitter) -> Self {
        match emitter.arch() {
            Arch::AArch64 => Self { receiver: 0, key: 8, method: 24 },
            Arch::X86_64 => Self { receiver: 8, key: 16, method: 32 },
        }
    }

    /// Stages the incoming operands and retains the receiver before dispatch.
    pub fn emit_acquire_receiver(&self, emitter: &mut impl Emitter) {
        let result = emitter.int_result_reg();
        let receiver = emitter.int_arg_reg_name(0);
        emit_store(emitter, receiver, self.receiver, 0);
        emit_store(emitter, emitter.int_arg_reg_name(1), self.key, 0);
        emitter.emit_reg_move(result, receiver);
        emitter.emit_call_label("__rt_incref");
        emit_load(emitter, result, self.receiver, 0);
        Self::RECEIVER_GUARD.emit_publish(emitter);
        emit_load(emitter, receiver, self.receiver, 0);
        emit_load(emitter, emitter.int_arg_reg_name(1), self.key, 0);
    }

    /// Protects the boxed key across a borrowing PHP method and retires it exactly once.
    pub fn emit_call_borrowing_key(&self, emitter: &mut impl Emitter, method: &str) {
        emit_store(emitter, method, self.method, 0);
        emitter.emit_reg_move(emitter.int_result_reg(), emitter.int_arg_reg_name(1));
        Self::KEY_GUARD.emit_publish(emitter);
        emit_load(emitter, method, self.method, 0);
        emit_load(emitter, emitter.int_arg_reg_name(0), self.receiver, 0);
        emit_load(emitter, emitter.int_arg_reg_name(1), self.key, 0);
        emitter.emit_call_reg(method);
        Self::KEY_GUARD.emit_detach(emitter);
        emit_release(emitter, self.key, 0, "__rt_decref_mixed");
    }

    /// Loads the original owned key for a native helper that consumes it.
    pub fn emit_transfer_key(&self, emitter: &mut impl Emitter) {
        emit_load_arguments(emitter, self.receiver, self.key, 0);
    }

    /// Retires a key with no consumer and restores the receiver for the diagnostic.
    pub fn emit_release_rejected_key(&self, emitter: &mut impl Emitter) {
        emit_release(emitter, self.key, 0, "__rt_decref_mixed");
        emit_load(emitter, emitter.int_arg_reg_name(0), self.receiver, 0);
    }

    /// Detaches and releases the retained receiver after key ownership has settled.
    pub fn emit_retire_receiver(&self, emitter: &mut impl Emitter) {
        Self::RECEIVER_GUARD.emit_detach(emitter);
        emit_release(emitter, self.receiver, 0, "__rt_decref_object");
    }
}

/// Materializes the key before the receiver above any pushed operand records.
fn emit_load_arguments(emitter: &mut impl Emitter, receiver: usize, key: usize, pushed: usize) {
    emit_load(emitter, emitter.int_arg_reg_name(1), key, pushed);
    emit_load(emitter, emitter.int_arg_reg_name(0), receiver, pushed);
}

/// Loads a caller slot while accounting for the ARM64 stack-based owner records.
fn emit_load(emitter: &mut impl Emitter, register: &str, slot: usize, pushed: usize) {
    match emitter.arch() {
        Arch::AArch64 if slot + pushed == 0 => {
            emitter.instruction(&format!("ldr {register}, [sp, #0]"));          // recover the first caller slot
        }
        Arch::AArch64 => emitter.emit_load_temporary_stack_slot(register, slot + pushed),
        Arch::X86_64 => emitter.load_at_offset(register, slot),
    }
}

/// Stores a caller slot while accounting for the ARM64 stack-based owner records.
fn emit_store(emitter: &mut impl Emitter, register: &str, slot: usize, pushed: usize) {
    match emitter.arch() {
        Arch::AArch64 if slot + pushed == 0 => {
            emitter.instruction(&format!("str {register}, [sp, #0]"));          // publish into the first caller slot
        }
        Arch::AArch64 => emitter.emit_store_to_sp(register, slot + pushed),
        Arch::X86_64 => emitter.store_at_offset(register, slot),
    }
}

/// Publishes one owning offset argument before its PHP borrower can throw or collect.
fn emit_publish(emitter: &mut impl Emitter, slot: usize, pushed: usize) {
    let address = match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("add x11, sp, #{}", slot + pushed));   // address the owning slot below active records
            "x11"
        }
        Arch::X86_64 => {
            emitter.emit_frame_slot_address("r11", slot);
            "r11"
        }
    };
    emitter.emit_reserve_temporary_stack(RECORD_BYTES);
    owner_records::publish_stack(emitter, address, 0, owner_records::Context {
        head: crate::exception_state::CALL_FRAME_CHAIN.symbol(),
        cleanup: "__rt_cleanup_call_operand_owner",
        visitor: "__rt_gc_operand_frame_owners",
    });
}

/// Detaches the innermost offset argument record before ordinary cleanup.
fn emit_detach(emitter: &mut impl Emitter) {
    let record = emitter.secondary_scratch_reg();
    emitter.comment("detach temporary call operand owner");
    emitter.emit_temporary_stack_address(record, 0);
    owner_records::unlink_record(emitter, crate::exception_state::CALL_FRAME_CHAIN.symbol());
    emitter.emit_release_temporary_stack(RECORD_BYTES);
}

/// Releases the owner from a caller-selected slot using the requested native discipline.
fn emit_release(emitter: &mut impl Emitter, slot: usize, pushed: usize, release: &str) {
    emit_load(emitter, emitter.int_result_reg(), slot, pushed);
    emitter.emit_call_label(release);
}
