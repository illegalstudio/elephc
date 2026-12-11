//! Purpose:
//! Protects staged array-write values through diagnostic and property callbacks.
//!
//! Called from:
//! - The compiler's boxed array and property write adapters.
//!
//! Key details:
//! - Both forms protect an existing ownership obligation without retaining a second reference.
//! - A successful prepare transfers the guarded obligation to the consuming setter.

use crate::{Emitter, owner_records::{self, StackOperandOwner}};

/// Diagnoses a float key while the write temporarily owns the box spilled at the stack base.
pub fn emit_diagnose_stacked_write_key(emitter: &mut impl Emitter) {
    let address = emitter.tertiary_scratch_reg();
    emitter.emit_temporary_stack_address(address, 0);
    owner_records::push_call_operand(emitter, address, false);
    emitter.emit_call_label("__rt_float_key_to_int");
    owner_records::pop_call_operand(emitter);
}

/// Stages a write's owned value across arbitrary PHP property lookup.
pub struct GuardedArrayWriteValue;

impl GuardedArrayWriteValue {
    /// Publishes an unwind root for the owned box in the integer result register.
    pub fn emit_stage(emitter: &mut impl Emitter) -> Self {
        emitter.emit_reserve_temporary_stack(StackOperandOwner::BYTES);
        StackOperandOwner::new(0).emit_publish_result(emitter);
        Self
    }

    /// Detaches the unwind root and passes the owned box to the consuming setter.
    pub fn emit_transfer(self, emitter: &mut impl Emitter, destination: &str) {
        StackOperandOwner::new(0).emit_unlink(emitter);
        emitter.emit_load_temporary_stack_slot(destination, 0);
        emitter.emit_release_temporary_stack(StackOperandOwner::BYTES);
    }
}
