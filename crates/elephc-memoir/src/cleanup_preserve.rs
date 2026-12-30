//! Purpose:
//! Completes one frame-local cleanup while preserving the exception already being unwound.
//!
//! Called from:
//! - Exceptional PHP frame callbacks through the shared typed ABI cleanup helpers.
//!
//! Key details:
//! - C arguments are a unary release entry and its owned payload.
//! - Destructor exceptions join the active chain and never escape this cleanup call.
//! - The integer result reports whether this cleanup caught a new throw.

use crate::{abi, Emitter, FrameOffset, TargetAbi};
use crate::exception_state::ACTIVE_EXCEPTION;

/// Declares the runtime's pending-exception owner slot.
pub fn append_storage(out: &mut String, target: &impl crate::data::DataTarget) {
    crate::exception_state::append_active_storage(out, target);
}

/// Consumes an owned Mixed Throwable box and publishes one independent object owner.
pub fn emit_publish_owned_mixed_exception(emitter: &mut impl Emitter) {
    abi::emit_frame_prologue(emitter, 32);
    crate::values::mixed_transfer::emit_detach_owned_refcounted_payload(emitter);
    let result = emitter.int_result_reg();
    ACTIVE_EXCEPTION.emit_publish(emitter, result);
    abi::emit_frame_restore(emitter, 32);
}

const FRAME: usize = 64;
const ENTRY: usize = 8;
const PAYLOAD: usize = 16;
const PENDING: usize = 24;
const CAUGHT: usize = 32;

/// Releases an ordinary source object directly when there is no older exception to preserve.
/// The caller must provide complete unwind roots and permit a new throw to propagate at this site.
/// Bounded drains use the existing protected entry instead, as do all host library boundaries.
pub fn emit_normal_object_retirement_gate(
    emitter: &mut impl Emitter, protected: &str, done: &str,
) {
    if emitter.cdylib_boundary() || emitter.phpext_output() { return; }
    let scratch = if emitter.arch() == crate::Arch::AArch64 { "x9" } else { "r10" };
    ACTIVE_EXCEPTION.emit_load(emitter, scratch);
    if emitter.arch() == crate::Arch::AArch64 {
        emitter.instruction(&format!("cbnz {scratch}, {protected}"));           // an older pending Throwable requires bounded preservation and chaining
    } else {
        emitter.instruction("test r10, r10");                                   // ordinary source cleanup may propagate only a new exception
        emitter.instruction(&format!("jne {protected}"));                       // keep the existing boundary while an older Throwable is active
    }
    abi::emit_call_label(emitter, crate::cleanup::NativeOwnerRelease::Object.entry());
    abi::emit_jump(emitter, done);
    emitter.label(protected);
}

/// Emits a bounded release that republishes the accumulated Throwable and returns its caught flag.
pub fn emit_cleanup_preserve_exception(emitter: &mut impl Emitter) {
    let result = abi::int_result_reg(emitter);
    emitter.blank();
    emitter.label_global("__rt_cleanup_preserve_exception");
    crate::cleanup_fast_paths::program::emit_gate(emitter, "__rt_cleanup_preserve_program");
    abi::emit_frame_prologue(emitter, FRAME);
    for (index, offset) in [ENTRY, PAYLOAD].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter, index), offset);
    }
    emit_take_exception(emitter, FrameOffset::new(PENDING));
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter, 0), ENTRY);
    abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter, 1), PAYLOAD);
    abi::emit_frame_slot_address(emitter, abi::int_arg_reg_name(emitter, 2), PENDING);
    abi::emit_call_label(emitter, "__rt_cleanup_invoke");
    abi::store_at_offset(emitter, result, CAUGHT);
    emit_restore_exception(emitter, FrameOffset::new(PENDING));
    abi::load_at_offset(emitter, result, CAUGHT);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Calls unary cleanup, accumulating its exception and returning whether this call caught one.
pub fn emit_unary_cleanup_preserving_exception(emitter: &mut impl TargetAbi, entry: &str, payload: &str) {
    let arg0 = abi::int_arg_reg_name(emitter, 0);
    let arg1 = abi::int_arg_reg_name(emitter, 1);
    abi::emit_reg_move(emitter, arg1, payload);
    abi::emit_symbol_address(emitter, arg0, entry);
    abi::emit_call_label(emitter, "__rt_cleanup_preserve_exception");
}

/// Transfers the current exception owner into the frame slot used by guarded releases.
pub fn emit_take_exception(emitter: &mut impl TargetAbi, pending: FrameOffset) {
    crate::exception_state::emit_take_to_frame(emitter, pending);
}

/// Republishes the accumulated exception from the retiring cleanup frame.
pub fn emit_restore_exception(emitter: &mut impl TargetAbi, pending: FrameOffset) {
    crate::exception_state::emit_restore_from_frame(emitter, pending);
}
