//! Purpose:
//! Invokes a callable descriptor while owning its temporary boxed argument array.
//!
//! Called from:
//! - Descriptor-backed array callback wrappers and extern callback trampolines.
//!
//! Key details:
//! - The argument box is consumed on normal and exceptional exits.
//! - Separate entries distinguish borrowed descriptors from caller-transferred descriptor owners.
//! - A third hidden ABI argument carries the invocation-site scope/strictness profile through the
//!   exception boundary. The value is frame-owned, so nesting, throws and fibers cannot clobber it.
//! - A local native handler keeps cleanup below the caller's exception boundary.
//! - Slots are cleared before release so a cleanup throw cannot release an owner twice.

use crate::{
    Emitter, FrameOffset, abi,
    cleanup::boundary::CleanupBoundary,
    exception_state,
    frame_owners, gc_frame_slots,
    layout::TRY_HANDLER_SLOT_SIZE,
    owner_records::{self, Context},
};

use super::layout::{DescriptorField, emit_load_descriptor_field};

const FRAME_SIZE: usize = TRY_HANDLER_SLOT_SIZE + 128;
const OWNER_RECORD: usize = 112;
const OWNER_VISITOR: &str = "__rt_callable_owned_args_frame_owners";
const OWNER_CLEANUP: &str = "__rt_callable_owned_args_frame_cleanup";
const HANDLER_OFFSET: usize = FRAME_SIZE - 16;
const DESCRIPTOR: usize = 8;
const ARGUMENTS: usize = 16;
const RESULT: usize = 24;
const PENDING: usize = 32;
const PREVIOUS: usize = 40;
const OWNED_DESCRIPTOR: usize = 48;
const INVOCATION_SCOPE: usize = 56;

/// Emits a consuming argument-container boundary using the descriptor's three-argument native ABI.
/// Returns an owned Mixed cell, or rethrows only after releasing the arguments and interrupted result.
pub fn emit_callable_invoke_owned_args(emitter: &mut impl Emitter) {
    let result = abi::int_result_reg(emitter);
    let descriptor_arg = abi::int_arg_reg_name(emitter, 0);
    let array_arg = abi::int_arg_reg_name(emitter, 1);
    let invoker = abi::secondary_scratch_reg(emitter);
    let caught = "__rt_callable_owned_args_caught";
    let cleanup = "__rt_callable_owned_args_cleanup";
    let returned = "__rt_callable_owned_args_return";

    emitter.blank();
    emit_owned_args_entry(emitter, "__rt_callable_invoke_owned_args", false);
    abi::emit_jump(emitter, "__rt_callable_owned_args_enter");
    emit_owned_args_entry(emitter, "__rt_callable_invoke_owned_descriptor_args", true);
    // The borrowed entry branches across the second global entry. Keep its shared
    // body reachable as a Mach-O atom when only the borrowed entry is referenced.
    emitter.label_shared("__rt_callable_owned_args_enter");
    // -- preserve inputs and install a boundary before entering the descriptor invoker --
    clear_slot(emitter, RESULT);
    clear_slot(emitter, PENDING);
    let boundary = CleanupBoundary::new(FrameOffset::new(HANDLER_OFFSET));
    boundary.emit_park_exception(emitter, FrameOffset::new(PREVIOUS));
    emitter.emit_temporary_stack_address(result, 0);
    owner_records::publish_stack(
        emitter, result, FRAME_SIZE - 16 - OWNER_RECORD,
        Context {
            head: exception_state::CALL_FRAME_CHAIN.symbol(),
            cleanup: OWNER_CLEANUP,
            visitor: OWNER_VISITOR,
        },
    );
    boundary.emit_install(emitter, caught);
    abi::load_at_offset(emitter, descriptor_arg, DESCRIPTOR);
    abi::load_at_offset(emitter, array_arg, ARGUMENTS);
    abi::load_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter, 2),
        INVOCATION_SCOPE,
    );
    emit_load_descriptor_field(emitter, invoker, descriptor_arg, DescriptorField::Invoker);
    abi::emit_call_reg(emitter, invoker);
    abi::store_at_offset(emitter, result, RESULT);

    // -- release argument ownership before transferring a successful result --
    emitter.label(cleanup);
    release_mixed_slot(emitter, ARGUMENTS);
    frame_owners::emit_release(
        emitter, FrameOffset::new(OWNED_DESCRIPTOR), "__rt_callable_descriptor_release",
    );
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_branch_if_int_result_zero(emitter, returned);
    release_mixed_slot(emitter, RESULT);
    exception_state::emit_chain_parked_previous(
        emitter, FrameOffset::new(PENDING), FrameOffset::new(PREVIOUS),
    );
    exception_state::emit_restore_from_frame(emitter, FrameOffset::new(PENDING));
    clear_slot(emitter, PENDING);
    boundary.emit_restore(emitter);
    unlink_owner_record(emitter);
    abi::emit_frame_restore(emitter, FRAME_SIZE);
    abi::emit_jump(emitter, "__rt_throw_current");

    emitter.label(returned);
    exception_state::emit_restore_from_frame(emitter, FrameOffset::new(PREVIOUS));
    boundary.emit_restore(emitter);
    abi::load_at_offset(emitter, result, RESULT);
    unlink_owner_record(emitter);
    abi::emit_frame_restore(emitter, FRAME_SIZE);
    abi::emit_return(emitter);

    // -- retain the newest throw and continue cleaning any still-owned slots --
    emitter.label(caught);
    exception_state::emit_capture_cleanup_throw(emitter, FrameOffset::new(PENDING));
    abi::emit_jump(emitter, cleanup);

    // The inner handler retains cleanup responsibility when a native throw returns to it.
    emitter.label_global(OWNER_CLEANUP);
    abi::emit_load_int_immediate(emitter, result, 0);
    abi::emit_return(emitter);
    let offsets = [ARGUMENTS, OWNED_DESCRIPTOR, RESULT, PENDING, PREVIOUS]
        .map(|offset| FRAME_SIZE - 16 - offset);
    gc_frame_slots::emit_native_frame_owners(emitter, OWNER_VISITOR, &offsets);
}

/// Saves both ABI inputs and records whether this entry consumes the descriptor owner.
fn emit_owned_args_entry(emitter: &mut impl Emitter, label: &str, owns_descriptor: bool) {
    emitter.label_global(label);
    abi::emit_frame_prologue(emitter, FRAME_SIZE);
    let descriptor = abi::int_arg_reg_name(emitter, 0);
    abi::store_at_offset(emitter, descriptor, DESCRIPTOR);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter, 1), ARGUMENTS);
    abi::store_at_offset(
        emitter,
        abi::int_arg_reg_name(emitter, 2),
        INVOCATION_SCOPE,
    );
    if owns_descriptor {
        abi::store_at_offset(emitter, descriptor, OWNED_DESCRIPTOR);
    } else {
        clear_slot(emitter, OWNED_DESCRIPTOR);
    }
}

/// Releases a boxed owner after clearing its slot, leaving reentrant cleanup idempotent.
fn release_mixed_slot(emitter: &mut impl Emitter, offset: usize) {
    frame_owners::emit_release(emitter, FrameOffset::new(offset), "__rt_decref_mixed");
}

/// Clears one cleanup slot without disturbing a loaded owner or either exception-chain argument.
fn clear_slot(emitter: &mut impl Emitter, offset: usize) {
    frame_owners::emit_clear(emitter, FrameOffset::new(offset));
}

/// Unlinks the exact descriptor boundary record without touching ABI result registers.
fn unlink_owner_record(emitter: &mut impl Emitter) {
    let record = emitter.secondary_scratch_reg();
    emitter.emit_frame_slot_address(record, OWNER_RECORD);
    owner_records::unlink_record(emitter, exception_state::CALL_FRAME_CHAIN.symbol());
}
