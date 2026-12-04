//! Purpose:
//! Roots the temporary user-wrapper receiver and its boxed stat result.
//!
//! Called from:
//! - The compiler runtime's user-wrapper path-stat dispatcher.
//!
//! Key details:
//! - The receiver remains rooted across method dispatch and result normalization.
//! - Releasing the receiver first keeps the result visible to GC and exception cleanup.

use crate::{
    Arch, Emitter, RecordOffset, abi, exception_state, frame_owners, gc_frame_slots, owner_records,
};

const CONTEXT: owner_records::Context<'static> = owner_records::Context {
    head: exception_state::CALL_FRAME_CHAIN.symbol(),
    cleanup: "__rt_user_wrapper_stat_cleanup_owners",
    visitor: "__rt_gc_user_wrapper_stat_owners",
};

/// Owner and activation slots within a native wrapper dispatch frame.
pub struct WrapperStatOwners {
    receiver: usize,
    result: usize,
    record: usize,
}

impl WrapperStatOwners {
    /// Reserves spills and the complete owner activation on both target ABIs.
    pub const FRAME_BYTES: usize = 112;

    /// Selects the stat dispatch frame slots for this architecture.
    pub fn new(arch: Arch) -> Self {
        match arch {
            Arch::AArch64 => Self { receiver: 48, result: 56, record: 64 },
            Arch::X86_64 => Self {
                receiver: Self::FRAME_BYTES - 32,
                result: Self::FRAME_BYTES - 40,
                record: 0,
            },
        }
    }

    /// Adopts the receiver in the result register and links both owner slots.
    pub fn emit_publish(&self, emitter: &mut impl Emitter) {
        let receiver = abi::int_result_reg(emitter);
        let empty = abi::secondary_scratch_reg(emitter);
        emitter.emit_store_to_sp(receiver, self.receiver);
        emitter.emit_load_int_immediate(empty, 0);
        emitter.emit_store_to_sp(empty, self.result);
        emitter.emit_temporary_stack_address(receiver, 0);
        owner_records::publish_stack(emitter, receiver, self.record, CONTEXT);
    }

    /// Borrows the current receiver for method lookup or dispatch.
    pub fn emit_load_receiver(&self, emitter: &mut impl Emitter, destination: &str) {
        emitter.emit_load_temporary_stack_slot(destination, self.receiver);
    }

    /// Adopts the normalized result until receiver retirement completes.
    pub fn emit_handoff(&self, emitter: &mut impl Emitter) {
        emitter.emit_store_to_sp(abi::int_result_reg(emitter), self.result);
        self.emit_retire_receiver(emitter);
        frame_owners::emit_take_stack(emitter, RecordOffset::new(self.result));
    }

    /// Takes the receiver before releasing it, keeping the other slot rooted.
    pub fn emit_retire_receiver(&self, emitter: &mut impl Emitter) {
        frame_owners::emit_take_stack(emitter, RecordOffset::new(self.receiver));
        abi::emit_call_label(emitter, "__rt_decref_any");
        let record = abi::secondary_scratch_reg(emitter);
        emitter.emit_temporary_stack_address(record, self.record);
        owner_records::unlink_record(emitter, CONTEXT.head);
    }

    /// Emits unwind cleanup and the collector visitor over the two physical owner slots.
    pub fn emit_callbacks(&self, emitter: &mut impl Emitter) {
        frame_owners::emit_addressed_unwind_cleanup(emitter, CONTEXT.cleanup, &[
            (self.result, "__rt_decref_any"),
            (self.receiver, "__rt_decref_any"),
        ]);
        gc_frame_slots::emit_native_frame_owners(emitter, CONTEXT.visitor, &[self.receiver, self.result]);
    }
}
