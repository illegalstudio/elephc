//! Purpose:
//! Owns the construction, property transfer, and per-direction owners of a user filter.
//!
//! Called from:
//! - Native user-filter attachment before the filter lifecycle callback runs.
//!
//! Key details:
//! - Params and the new receiver use separate guards until the property and fd table own them.
//! - Replacing the default publishes the new value before its predecessor can run cleanup.

use crate::{Arch, Emitter, cleanup::NativeOwnerRelease, frame_owners, guarded_owners, incref};
use crate::values::object_storage;

const PARAMS_GUARD: [usize; 2] = [48, 80];
const RECEIVER_GUARD: [usize; 2] = [80, 112];

/// Returns the slots carrying params and receiver in this attach frame.
fn slots(arch: Arch) -> (usize, usize) {
    match arch {
        Arch::AArch64 => (16, 32),
        Arch::X86_64 => (24, 40),
    }
}

/// Protects params across receiver construction.
pub fn emit_guard_params(emitter: &mut impl Emitter) {
    let (params, _) = slots(emitter.arch());
    frame_owners::emit_load_runtime_slot(emitter, emitter.int_result_reg(), params);
    guarded_owners::emit_publish_in_frame(emitter, PARAMS_GUARD[0], PARAMS_GUARD[1]);
}

/// Detaches the params guard before the failure path retires its spill.
pub fn emit_detach_params(emitter: &mut impl Emitter) {
    guarded_owners::emit_detach_in_frame(emitter, PARAMS_GUARD[0], PARAMS_GUARD[1]);
}

/// Retires untransferred params from a refused or failed attachment.
pub fn emit_retire_params(emitter: &mut impl Emitter) {
    let (params, _) = slots(emitter.arch());
    frame_owners::emit_retire_runtime_slot(emitter, params, NativeOwnerRelease::Dynamic);
}

/// Adopts the receiver while params transfer into its property or are retired.
pub fn emit_guard_receiver(emitter: &mut impl Emitter) {
    let (_, receiver) = slots(emitter.arch());
    let result = emitter.int_result_reg();
    frame_owners::emit_store_runtime_slot(emitter, result, receiver);
    guarded_owners::emit_publish_in_frame(emitter, RECEIVER_GUARD[0], RECEIVER_GUARD[1]);
    emit_detach_params(emitter);
    frame_owners::emit_load_runtime_slot(emitter, result, receiver);
}

/// Publishes params at the supplied property offset, or drops them if the class has no slot.
pub fn emit_publish_params_property(emitter: &mut impl Emitter, offset: &str) {
    let (params, receiver) = slots(emitter.arch());
    let (value, address, former, absent, done) = match emitter.arch() {
        Arch::AArch64 => ("x10", "x11", "x12", "__rt_sfau_params_no_slot", "__rt_sfau_params_done"),
        Arch::X86_64 => ("r10", "rcx", "r11", "__rt_sfau_params_no_slot_x86", "__rt_sfau_params_done_x86"),
    };
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("cbz {offset}, {absent}")), // no slot can take the params
        Arch::X86_64 => emitter.emit_branch_if_zero_wide(offset, absent),
    }
    let result = emitter.int_result_reg();
    frame_owners::emit_load_runtime_slot(emitter, value, params);
    object_storage::emit_slot_address(emitter, address, result, offset);
    object_storage::emit_load_slot_low(emitter, former, address);
    object_storage::emit_store_slot_low(emitter, value, address);
    object_storage::emit_clear_slot_high(emitter, address);
    emitter.emit_reg_move(result, former);
    emitter.emit_call_label(NativeOwnerRelease::Dynamic.entry());
    frame_owners::emit_load_runtime_slot(emitter, result, receiver);
    emitter.emit_jump(done);
    emitter.label(absent);
    emit_retire_params(emitter);
    frame_owners::emit_load_runtime_slot(emitter, result, receiver);
    emitter.label(done);
}

/// Transfers the receiver to its fd entries and adds a second owner for bidirectional attachment.
pub fn emit_prepare_direction_owners(emitter: &mut impl Emitter) {
    guarded_owners::emit_detach_in_frame(emitter, RECEIVER_GUARD[0], RECEIVER_GUARD[1]);
    let (_, receiver) = slots(emitter.arch());
    let result = emitter.int_result_reg();
    frame_owners::emit_load_runtime_slot(emitter, result, receiver);
    let single = match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("ldr x9, [sp, #8]");                            // reload the configured direction mask
            emitter.instruction("cmp x9, #3");                                  // both directions require two owners
            emitter.instruction("b.ne __rt_sfau_single_owner");                 // one direction transfers the first owner
            "__rt_sfau_single_owner"
        }
        Arch::X86_64 => {
            emitter.instruction("cmp QWORD PTR [rbp - 16], 3");                 // both directions require two owners
            emitter.instruction("jne __rt_sfau_single_owner_x86");              // one direction transfers the first owner
            "__rt_sfau_single_owner_x86"
        }
    };
    incref::emit_retain_pointer(emitter, result);
    emitter.label(single);
    frame_owners::emit_load_runtime_slot(emitter, result, receiver);
}
