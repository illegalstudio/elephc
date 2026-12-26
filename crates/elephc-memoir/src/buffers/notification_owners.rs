//! Purpose:
//! Roots notification arguments and the descriptor that invokes the PHP callback.
//!
//! Called from:
//! - Native HTTP stream notification dispatch on both supported architectures.
//!
//! Key details:
//! - The descriptor retains an independent lease if the callback changes the ambient slot.
//! - The unwind visitor observes only actual owners and clears each slot before retirement.

use super::stream_context_owners;
use crate::{Arch, Emitter, RecordOffset, exception_state, frame_owners, gc_frame_slots, owner_records};

const CONTEXT: owner_records::Context<'static> = owner_records::Context {
    head: exception_state::CALL_FRAME_CHAIN.symbol(),
    cleanup: "__rt_http_notification_cleanup",
    visitor: "__rt_gc_http_notification_owners",
};

/// Collector-visible owners in a stream notification invocation.
pub struct NotificationOwners {
    array: usize,
    boxed: usize,
    descriptor: usize,
    record: usize,
}

impl NotificationOwners {
    /// Full native frame reservation including argument spills and the owner activation.
    pub const FRAME_BYTES: usize = 144;

    /// Selects the physical owner slots for the target frame.
    pub fn new(arch: Arch) -> Self {
        match arch {
            Arch::AArch64 => Self { array: 48, boxed: 64, descriptor: 56, record: 80 },
            Arch::X86_64 => Self { array: 72, boxed: 56, descriptor: 64, record: 0 },
        }
    }

    /// Acquires the current ambient callback or skips the dispatch when it is absent.
    pub fn emit_publish(&self, emitter: &mut impl Emitter, absent: &str) {
        let result = emitter.int_result_reg();
        stream_context_owners::emit_load_notification(emitter, result);
        emitter.emit_branch_if_int_result_zero(absent);
        emitter.emit_store_to_sp(result, self.descriptor);
        emitter.emit_call_label("__rt_incref");
        let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
        emitter.emit_store_zero_to_address(stack, self.array);
        emitter.emit_store_zero_to_address(stack, self.boxed);
        emitter.emit_temporary_stack_address(result, 0);
        owner_records::publish_stack(emitter, result, self.record, CONTEXT);
    }

    /// Adopts the allocated raw argument array before constructing its values.
    pub fn emit_adopt_array(&self, emitter: &mut impl Emitter) {
        emitter.emit_store_to_sp(emitter.int_result_reg(), self.array);
    }

    /// Borrows the raw argument array for filling or boxing.
    pub fn emit_load_array(&self, emitter: &mut impl Emitter, destination: &str) {
        emitter.emit_load_temporary_stack_slot(destination, self.array);
    }

    /// Adopts the boxed argument view, then lends both ABI arguments to the dispatcher.
    pub fn emit_prepare_call(&self, emitter: &mut impl Emitter) {
        emitter.emit_store_to_sp(emitter.int_result_reg(), self.boxed);
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), self.descriptor);
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(1), self.boxed);
    }

    /// Retires all owners, leaving unretired slots visible if a destructor throws.
    pub fn emit_finish(&self, emitter: &mut impl Emitter) {
        for (offset, release) in self.releases() {
            frame_owners::emit_take_stack(emitter, RecordOffset::new(offset));
            emitter.emit_call_label(release);
        }
        let record = emitter.secondary_scratch_reg();
        emitter.emit_temporary_stack_address(record, self.record);
        owner_records::unlink_record(emitter, CONTEXT.head);
    }

    /// Emits all-slot retirement on unwind and exact collector traversal.
    pub fn emit_callbacks(&self, emitter: &mut impl Emitter) {
        frame_owners::emit_addressed_unwind_cleanup(emitter, CONTEXT.cleanup, &self.releases());
        gc_frame_slots::emit_native_frame_owners(emitter, CONTEXT.visitor, &[self.array, self.boxed, self.descriptor]);
    }

    /// Maps each slot to the retirement entry for the kind of lease it owns.
    fn releases(&self) -> [(usize, &'static str); 3] {
        [
            (self.boxed, "__rt_decref_mixed"),
            (self.array, "__rt_decref_any"),
            (self.descriptor, "__rt_callable_descriptor_release"),
        ]
    }
}
