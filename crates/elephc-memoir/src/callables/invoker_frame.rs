//! Purpose:
//! Balances descriptor-invoker argument owners at the borrowed native-call boundary.
//!
//! Called from:
//! - The indexed/associative invoker argument builders and normal/exception exits.
//!
//! Key details:
//! - Arrays and Mixed arguments get independent callee shadows; invocation leases remain caller-owned.
//! - Object and iterable argument leases also remain caller-owned, even when the callee borrows them.
//! - By-value strings have detached buffers owned here, including defaults and scalar coercions.
//! - Frame slots start empty and are cleared before release, including partial preparation failures.
//! - Temporary reference cells are managed owners; borrowed markers and hidden captures are not.
//! - Raw callable descriptors require their own release entry, not the heap-kind dispatcher.

use super::invoker_exit::{self, INVOKER_EXIT_ESCAPE, INVOKER_EXIT_MAX_OWNERS, INVOKER_EXIT_NORMAL};
use crate::{
    Emitter, FrameOffset, abi, cleanup_preserve, exception_state,
    frame_owners, gc_frame_slots, owner_records::{self, Context, RECORD_BYTES},
};

/// Identifies how a staged native argument owner must be retired.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum InvokerArgumentOwnerKind {
    /// A managed heap cell, string buffer or container pointer.
    Heap,
    /// A raw callable descriptor that needs descriptor-specific retirement.
    Descriptor,
}

/// Frame-relative slots for the caller-owned argument cells and an in-flight boxed return.
pub struct InvokerArgumentOwners {
    first_offset: usize,
    count: usize,
    frame_size: usize,
    descriptor_slots: Vec<bool>,
}

impl InvokerArgumentOwners {
    /// Appends cleanup slots beyond the existing frame and any native exception boundary.
    pub fn new(base_frame_size: usize, count: usize) -> Self {
        Self {
            first_offset: base_frame_size - 8,
            count,
            frame_size: base_frame_size + ((count + 2) * 8).div_ceil(16) * 16
                + RECORD_BYTES,
            descriptor_slots: vec![false; count],
        }
    }

    /// Returns the aligned frame size including every argument and the boxed return slot.
    pub fn frame_size(&self) -> usize {
        self.frame_size
    }

    /// Exposes existing argument and result leases while the invoker can be suspended.
    pub fn link_frame(&self, emitter: &mut impl Emitter, visitor: &str) {
        let base = abi::int_result_reg(emitter);
        // A data pointer equal to its record identifies a compact single-owner guard.
        // Point at the separate inventory so the collector selects this extended visitor.
        emitter.emit_temporary_stack_address(base, RECORD_BYTES);
        owner_records::publish_stack(emitter, base, 0, Context {
            head: exception_state::CALL_FRAME_CHAIN.symbol(),
            cleanup: &format!("{visitor}_cleanup"),
            visitor,
        });
    }

    /// Removes the exact record after the local exception boundary has finished its cleanup.
    pub fn unlink_frame(&self, emitter: &mut impl Emitter) {
        let record = emitter.secondary_scratch_reg();
        emitter.emit_frame_slot_address(record, self.frame_size - 16);
        owner_records::unlink_record(emitter, exception_state::CALL_FRAME_CHAIN.symbol());
    }

    /// Borrows the same physical slots that normal and exceptional invoker cleanup consume.
    pub fn emit_frame_visitor(&self, emitter: &mut impl Emitter, visitor: &str) {
        // The invoker's inner handler drains these slots after native unwinding returns to it.
        emitter.label_global(&format!("{visitor}_cleanup"));
        abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
        abi::emit_return(emitter);
        let offsets = (0..self.count + 2)
            .map(|index| self.frame_size - 16 - self.offset(index)
                - RECORD_BYTES).collect::<Vec<_>>();
        gc_frame_slots::emit_native_frame_owners(emitter, visitor, &offsets);
    }

    /// Returns the frame offset of an argument slot or the final boxed-return slot.
    fn offset(&self, index: usize) -> usize {
        self.first_offset + index * 8
    }

    /// Clears every cleanup slot without clobbering incoming descriptor/argument ABI registers.
    pub fn initialize(&self, emitter: &mut impl Emitter) {
        let zero = abi::secondary_scratch_reg(emitter);
        abi::emit_load_int_immediate(emitter, zero, 0);
        for index in 0..=self.count + 1 {
            abi::store_at_offset(emitter, zero, self.offset(index));
        }
    }

    /// Records the top pushed owner using the caller-selected native representation.
    pub fn record_pushed(
        &mut self, index: usize, kind: InvokerArgumentOwnerKind, emitter: &mut impl Emitter,
    ) {
        assert!(index < self.count, "invoker argument owner exceeds its frame layout");
        self.descriptor_slots[index] = kind == InvokerArgumentOwnerKind::Descriptor;
        let scratch = emitter.secondary_scratch_reg();
        emitter.emit_load_temporary_stack_slot(scratch, 0);
        emitter.store_at_offset(scratch, self.offset(index));
    }

    /// Adopts a managed reference cell or heap value whose pointer is the top pushed word.
    pub fn record_pushed_reference(&mut self, index: usize, emitter: &mut impl Emitter) {
        self.record_pushed(index, InvokerArgumentOwnerKind::Heap, emitter);
    }

    /// Roots an owned conversion input in the boxed-result slot before the native call starts.
    pub fn record_coercion_source(&self, emitter: &mut impl Emitter) {
        abi::store_at_offset(emitter, abi::int_result_reg(emitter), self.offset(self.count));
    }

    /// Retires the conversion root before its normal release, preserving the converted result.
    pub fn clear_coercion_source(&self, emitter: &mut impl Emitter) {
        self.clear_slot(self.count, emitter);
    }

    /// Preserves the boxed result across cleanup and transfers it only after all releases finish.
    pub fn finish_return(&self, emitter: &mut impl Emitter) {
        let result = abi::int_result_reg(emitter);
        abi::store_at_offset(emitter, result, self.offset(self.count));
        for index in 0..self.count {
            self.release_slot(index, emitter);
        }
        abi::load_at_offset(emitter, result, self.offset(self.count));
        self.clear_slot(self.count, emitter);
    }

    /// Finishes all owners after exception escape, accumulating further destructor throws.
    pub fn release_all(&self, emitter: &mut impl Emitter) {
        let pending = FrameOffset::new(self.offset(self.count + 1));
        cleanup_preserve::emit_take_exception(emitter, pending);
        for index in 0..=self.count {
            frame_owners::emit_guarded_release(
                emitter, FrameOffset::new(self.offset(index)), self.release_entry(index), pending,
            );
        }
        cleanup_preserve::emit_restore_exception(emitter, pending);
    }

    /// Reports whether the shared exits can describe every owner with their descriptor mask.
    pub fn shares_exit_routines(&self) -> bool {
        self.count <= INVOKER_EXIT_MAX_OWNERS
    }

    /// Passes the inventory and the two activation records to the shared exit.
    fn emit_exit_arguments(&self, emitter: &mut impl Emitter, boundary_base: usize) {
        let regs = invoker_exit::invoker_exit_arg_regs(emitter);
        let mut descriptor_mask = 0u64;
        for (index, descriptor) in self.descriptor_slots.iter().enumerate() {
            if *descriptor {
                descriptor_mask |= 1u64 << index;
            }
        }
        emitter.emit_frame_slot_address(regs[0], self.offset(0));
        abi::emit_load_int_immediate(emitter, regs[1], self.count as i64);
        abi::emit_load_int_immediate(emitter, regs[2], descriptor_mask as i64);
        emitter.emit_frame_slot_address(regs[3], boundary_base);
        emitter.emit_frame_slot_address(regs[4], self.frame_size - 16);
    }

    /// Returns through the shared routine while preserving the boxed result.
    pub fn emit_shared_exit_normal(&self, emitter: &mut impl Emitter, boundary_base: usize) {
        self.emit_exit_arguments(emitter, boundary_base);
        abi::emit_call_label(emitter, INVOKER_EXIT_NORMAL);
    }

    /// Retires owners and preserves the pending exception through the shared routine.
    pub fn emit_shared_exit_escape(&self, emitter: &mut impl Emitter, boundary_base: usize) {
        self.emit_exit_arguments(emitter, boundary_base);
        abi::emit_call_label(emitter, INVOKER_EXIT_ESCAPE);
    }

    /// Clears one owner before its release so reentrant cleanup cannot consume it twice.
    fn release_slot(&self, index: usize, emitter: &mut impl Emitter) {
        frame_owners::emit_release(emitter, FrameOffset::new(self.offset(index)), self.release_entry(index));
    }

    /// Selects descriptor cleanup only for raw callable arguments, never boxed returns or ref cells.
    fn release_entry(&self, index: usize) -> &'static str {
        if self.descriptor_slots.get(index).copied().unwrap_or(false) {
            "__rt_callable_descriptor_release"
        } else {
            "__rt_decref_any"
        }
    }

    /// Writes an empty cleanup marker while preserving the current result register.
    fn clear_slot(&self, index: usize, emitter: &mut impl Emitter) {
        frame_owners::emit_clear(emitter, FrameOffset::new(self.offset(index)));
    }
}
