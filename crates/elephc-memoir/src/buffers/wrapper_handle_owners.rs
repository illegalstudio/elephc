//! Purpose:
//! Owns the receiver and temporary results during native stream wrapper calls.
//!
//! Called from:
//! - Native userspace wrapper dispatch in the compiler runtime.
//!
//! Key details:
//! - The collector and unwinder see the same caller-owned slots.
//! - Slot selection and owner publication run together after PHP can reenter.

use super::stream_tables;
use crate::{
    Arch, Emitter, RecordOffset, activation_records::EXTENDED_BYTES, exception_state,
    frame_owners, gc_frame_slots, owner_records,
};

const CONTEXT: owner_records::Context<'static> = owner_records::Context {
    head: exception_state::CALL_FRAME_CHAIN.symbol(),
    cleanup: "__rt_user_wrapper_handle_cleanup",
    visitor: "__rt_gc_user_wrapper_handle_owners",
};
const RECEIVER: usize = 0;
const VALUE: usize = 16;
const ACTIVATION: usize = 32;

/// Stack-relative wrapper ownership record.
pub struct WrapperHandleOwners {
    base: usize,
}

impl WrapperHandleOwners {
    /// Storage for both owner slots, by-reference ABI padding, and the activation.
    pub const BYTES: usize = ACTIVATION + EXTENDED_BYTES;

    /// Selects the record's aligned base in the caller frame.
    pub const fn new(base: usize) -> Self {
        Self { base }
    }

    /// Adopts the receiver in the result register and initializes the opened-path slot.
    pub fn emit_adopt(&self, emitter: &mut impl Emitter) {
        let receiver = emitter.int_result_reg();
        let empty = emitter.secondary_scratch_reg();
        emitter.emit_store_to_sp(receiver, self.base + RECEIVER);
        emitter.emit_load_int_immediate(empty, 0);
        emitter.emit_store_to_sp(empty, self.base + VALUE);
        emitter.emit_store_to_sp(empty, self.base + VALUE + 8);
        emitter.emit_temporary_stack_address(receiver, self.base);
        owner_records::publish_stack(emitter, receiver, self.base + ACTIVATION, CONTEXT);
    }

    /// Acquires an independent receiver owner for a call that can close the table entry.
    pub fn emit_retain_receiver(&self, emitter: &mut impl Emitter) {
        let receiver = emitter.int_result_reg();
        emitter.emit_push_reg(receiver);
        emitter.emit_call_label("__rt_incref");
        emitter.emit_pop_reg(receiver);
        self.emit_adopt(emitter);
    }

    /// Borrows the receiver for lookup or method dispatch.
    pub fn emit_load_receiver(&self, emitter: &mut impl Emitter, receiver: &str) {
        emitter.emit_load_temporary_stack_slot(receiver, self.base + RECEIVER);
    }

    /// Supplies the current call's writable by-reference argument.
    pub fn emit_opened_path_address(&self, emitter: &mut impl Emitter, address: &str) {
        emitter.emit_temporary_stack_address(address, self.base + VALUE);
    }

    /// Retires the raw string or Mixed owner written through the by-reference slot.
    pub fn emit_retire_opened_path(&self, emitter: &mut impl Emitter) {
        frame_owners::emit_take_stack(emitter, RecordOffset::new(self.base + VALUE));
        emitter.emit_call_label("__rt_decref_any");
    }

    /// Finds a vacant slot and transfers the receiver without intervening calls.
    pub fn emit_publish_handle(
        &self, emitter: &mut impl Emitter, scan: &str, found: &str, full: &str,
    ) {
        stream_tables::emit_find_wrapper_slot(emitter, scan, found, full);
        let (stack, receiver) = match emitter.arch() {
            Arch::AArch64 => ("sp", "x13"),
            Arch::X86_64 => ("rsp", "r13"),
        };
        self.emit_load_receiver(emitter, receiver);
        emitter.emit_store_zero_to_address(stack, self.base + RECEIVER);
        stream_tables::emit_publish_wrapper_owner(emitter);
        self.emit_unlink(emitter);
    }

    /// Retires all owners and removes the now-empty activation.
    pub fn emit_retire(&self, emitter: &mut impl Emitter) {
        self.emit_retire_opened_path(emitter);
        self.emit_retire_receiver(emitter);
        self.emit_unlink(emitter);
    }

    /// Roots the returned box until the receiver has been retired.
    pub fn emit_box_handoff(&self, emitter: &mut impl Emitter) {
        emitter.emit_store_to_sp(emitter.int_result_reg(), self.base + VALUE);
        self.emit_retire_receiver(emitter);
        frame_owners::emit_take_stack(emitter, RecordOffset::new(self.base + VALUE));
        self.emit_unlink(emitter);
    }

    /// Clears the receiver lease before running its destructor.
    fn emit_retire_receiver(&self, emitter: &mut impl Emitter) {
        frame_owners::emit_take_stack(emitter, RecordOffset::new(self.base + RECEIVER));
        emitter.emit_call_label("__rt_decref_object");
    }

    /// Removes the activation after its owners have transferred or retired.
    fn emit_unlink(&self, emitter: &mut impl Emitter) {
        let record = emitter.secondary_scratch_reg();
        emitter.emit_temporary_stack_address(record, self.base + ACTIVATION);
        owner_records::unlink_record(emitter, CONTEXT.head);
    }
}

/// Emits the shared bounded unwind callback and collector slot visitor.
pub fn emit_wrapper_handle_callbacks(emitter: &mut impl Emitter) {
    frame_owners::emit_addressed_unwind_cleanup(
        emitter, CONTEXT.cleanup,
        &[(VALUE, "__rt_decref_any"), (RECEIVER, "__rt_decref_object")],
    );
    gc_frame_slots::emit_native_frame_owners(emitter, CONTEXT.visitor, &[RECEIVER, VALUE]);
}
