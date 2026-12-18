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
const SCALAR: usize = 8;
const VALUE: usize = 16;
const CLOSE_COUNTER: usize = 32;
const ACTIVATION: usize = 48;
const CLOSE_UNLOCK: &str = "__rt_user_wrapper_unlock_close";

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
        emitter.emit_store_to_sp(empty, self.base + CLOSE_COUNTER);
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

    /// Records a close restriction for the validated wrapper descriptor in the result register.
    pub fn emit_block_manual_close(&self, emitter: &mut impl Emitter, missing: &str) {
        let fd = emitter.int_result_reg();
        let (index, counter) = stream_tables::emit_check_wrapper_index(emitter, fd, missing);
        stream_tables::USER_WRAPPER_CLOSE_DEPTHS.emit_address(emitter, counter);
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction("add x10, x10, x9, lsl #3"),    // select the shared depth for the validated slot
            Arch::X86_64 => emitter.instruction("lea r10, [r10 + r9 * 8]"),     // select the shared depth for the validated slot
        }
        emitter.emit_store_to_sp(counter, self.base + CLOSE_COUNTER);
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.emit_load_from_address(index, counter, 0);
                emitter.instruction("add x9, x9, #1");                         // preserve an outer callback restriction
                emitter.emit_store_to_address(index, counter, 0);
            }
            Arch::X86_64 => emitter.instruction("inc QWORD PTR [r10]"),           // record the nested restriction
        }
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

    /// Preserves a non-owning result while retirement may reenter PHP.
    pub fn emit_scalar_handoff(&self, emitter: &mut impl Emitter) {
        let result = emitter.int_result_reg();
        emitter.emit_store_to_sp(result, self.base + SCALAR);
        self.emit_retire(emitter);
        emitter.emit_load_temporary_stack_slot(result, self.base + SCALAR);
    }

    /// Roots returned bytes until the receiver's potentially reentrant destructor has finished.
    pub fn emit_string_handoff(&self, emitter: &mut impl Emitter) {
        let (pointer, length) = emitter.string_result_regs();
        emitter.emit_store_to_sp(pointer, self.base + VALUE);
        emitter.emit_store_to_sp(length, self.base + VALUE + 8);
        self.emit_retire_receiver(emitter);
        self.emit_unlink(emitter);
        emitter.emit_load_temporary_stack_slot(pointer, self.base + VALUE);
        emitter.emit_load_temporary_stack_slot(length, self.base + VALUE + 8);
    }

    /// Clears the receiver lease before running its destructor.
    fn emit_retire_receiver(&self, emitter: &mut impl Emitter) {
        frame_owners::emit_take_stack(emitter, RecordOffset::new(self.base + CLOSE_COUNTER));
        emitter.emit_call_label(CLOSE_UNLOCK);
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

/// Checks a manual close before the caller can invalidate its PHP resource cell.
pub fn emit_branch_if_manual_close_blocked(emitter: &mut impl Emitter, blocked: &str, allowed: &str) {
    let result = emitter.int_result_reg();
    let (index, table) = stream_tables::emit_check_wrapper_index(emitter, result, allowed);
    stream_tables::USER_WRAPPER_CLOSE_DEPTHS.emit_load_indexed_word(emitter, index, index, table);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("cbnz {index}, {blocked}")), // refuse a close inside an active protected operation
        Arch::X86_64 => {
            emitter.instruction(&format!("test {index}, {index}"));             // inspect the current wrapper callback depth
            emitter.instruction(&format!("jne {blocked}"));                    // refuse a close inside an active protected operation
        }
    }
}

/// Emits the shared bounded unwind callback and collector slot visitor.
pub fn emit_wrapper_handle_callbacks(emitter: &mut impl Emitter) {
    emitter.label_global(CLOSE_UNLOCK);
    let done = "__rt_user_wrapper_unlock_close_done";
    emitter.emit_branch_if_int_result_zero(done);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [x0]");                                // recover the current depth from the exact published slot
            emitter.instruction("sub x9, x9, #1");                              // restore the enclosing callback's restriction
            emitter.instruction("str x9, [x0]");                                // retire precisely the restriction this scope owns
        }
        Arch::X86_64 => emitter.instruction("dec QWORD PTR [rax]"),               // retire precisely the restriction this scope owns
    }
    emitter.label(done);
    emitter.emit_return();
    frame_owners::emit_addressed_unwind_cleanup(
        emitter, CONTEXT.cleanup,
        &[(CLOSE_COUNTER, CLOSE_UNLOCK), (VALUE, "__rt_decref_any"), (RECEIVER, "__rt_decref_object")],
    );
    gc_frame_slots::emit_native_frame_owners(emitter, CONTEXT.visitor, &[RECEIVER, VALUE]);
}
