//! Purpose:
//! Retires one external owner while returning destructor exceptions through a boxed accumulator.
//!
//! Called from:
//! - Compiler C ABI adapters for foreign-owned values and staging pins.
//!
//! Key details:
//! - The host selects transfer and exception-boxing hooks; no native unwind escapes this body.
//! - Taking an owner precedes protected cleanup, and the new-throw status survives boxing.

use crate::{
    abi,
    activation_records::{GUARD_BYTES, GUARD_OWNER},
    cleanup::{Scope, boundary::CleanupBoundary},
    exception_state, frame_owners, guarded_owners, Arch, Emitter, FrameOffset, RecordOffset,
};

const FRAME: usize = 64;
const VALUE: usize = 8;
const OUTPUT: usize = 16;
const THROWN: usize = 24;
const CAUGHT: usize = 32;

/// Delivers a diagnostic from an owned foreign record passed in the result register.
/// Normal return leaves the record with its caller. Unwinding invokes the supplied cleanup.
pub fn emit_foreign_record_diagnostic(
    emitter: &mut impl Emitter,
    cleanup: &str,
    pointer_offset: usize,
    length_offset: usize,
) {
    let guard = RecordOffset::new(0);
    let owner = RecordOffset::new(GUARD_OWNER);
    let record = emitter.secondary_scratch_reg();
    emitter.emit_reserve_temporary_stack(GUARD_BYTES);
    guarded_owners::emit_publish_at_stack(
        emitter, emitter.int_result_reg(), cleanup, record, guard, owner,
    );
    emitter.emit_load_temporary_stack_slot(record, owner.bytes());
    let (pointer, length) = match emitter.arch() {
        Arch::AArch64 => ("x1", "x2"),
        Arch::X86_64 => ("rdi", "rsi"),
    };
    emitter.emit_load_from_address(pointer, record, pointer_offset);
    emitter.emit_load_from_address(length, record, length_offset);
    emitter.emit_call_label("__rt_diag_warning");
    guarded_owners::emit_detach_at_stack(emitter, guard);
    emitter.emit_release_temporary_stack(GUARD_BYTES);
}

/// Retires a guarded foreign record by passing its detached address to the C release entry.
pub fn emit_foreign_record_cleanup(emitter: &mut impl Emitter, entry: &str, release: &str) {
    emitter.label_global(entry);
    let record = emitter.secondary_scratch_reg();
    let argument = emitter.int_arg_reg_name(0);
    emitter.emit_reg_move(record, argument);
    frame_owners::emit_take_addressed(emitter, record, RecordOffset::new(GUARD_OWNER));
    emitter.emit_reg_move(argument, emitter.int_result_reg());
    emitter.emit_jump(release);
}

/// Host hooks for contained retirement of a foreign-owned value or staging record.
#[derive(Clone, Copy)]
pub struct Context<'a> {
    /// Caller-unique prefix for the native control-flow labels.
    pub prefix: &'a str,
    /// Optional transfer entry that consumes a staging record and returns its owned payload.
    pub take_owner: Option<&'a str>,
    /// Entry consuming an existing boxed exception into a native pending owner.
    pub take_pending: &'a str,
    /// Entry consuming a native pending owner into the caller's boxed accumulator.
    pub box_pending: &'a str,
}

/// Emits a complete release body below the host's exported entry label.
pub fn emit_body(emitter: &mut impl Emitter, context: Context<'_>) {
    let begin = format!("{}_begin", context.prefix);
    let done = format!("{}_return", context.prefix);
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    abi::emit_frame_prologue(emitter, FRAME);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter, 0), VALUE);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter, 1), OUTPUT);
    abi::load_at_offset(emitter, scratch, OUTPUT);
    abi::emit_load_from_address(emitter, result, scratch, 0);
    abi::emit_store_zero_to_address(emitter, scratch, 0);
    abi::emit_branch_if_int_result_zero(emitter, &begin);
    abi::emit_call_label(emitter, context.take_pending);
    emitter.label(&begin);
    abi::store_at_offset(emitter, result, THROWN);
    abi::load_at_offset(emitter, result, VALUE);
    if let Some(take_owner) = context.take_owner {
        abi::emit_reg_move(emitter, abi::int_arg_reg_name(emitter, 0), result);
        abi::emit_call_label(emitter, take_owner);
    }
    // The generic release suppresses child decrefs for graph members swept by the collector.
    crate::cleanup::invoke::emit_guarded_cleanup_call(emitter, "__rt_decref_any", result, THROWN);
    abi::store_at_offset(emitter, result, CAUGHT);
    abi::load_at_offset(emitter, result, THROWN);
    abi::emit_branch_if_int_result_zero(emitter, &done);
    abi::emit_call_label(emitter, context.box_pending);
    abi::load_at_offset(emitter, scratch, OUTPUT);
    abi::emit_store_to_address(emitter, result, scratch, 0);
    emitter.label(&done);
    abi::load_at_offset(emitter, result, CAUGHT);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);
}

/// Frame storage for a foreign callback which reports a status instead of unwinding.
#[derive(Clone, Copy)]
pub struct ForeignCleanup {
    scope: Scope,
    callback: CleanupBoundary,
    pending: FrameOffset,
    previous: FrameOffset,
    failed: FrameOffset,
}

impl ForeignCleanup {
    /// Describes callback, cleanup and suspended exception slots in the caller's frame.
    pub const fn new(
        scope: Scope, handler: FrameOffset, pending: FrameOffset, previous: FrameOffset, failed: FrameOffset,
    ) -> Self {
        Self { scope, callback: CleanupBoundary::new(handler), pending, previous, failed }
    }

    /// Parks an enclosing PHP exception before calling back into PHP.
    pub fn emit_enter(self, emitter: &mut impl Emitter) {
        exception_state::emit_take_to_frame(emitter, self.previous);
    }

    /// Contains an invocation before it can unwind into its foreign caller.
    pub fn emit_install_callback(self, emitter: &mut impl Emitter, caught: &str) {
        self.callback.emit_install(emitter, caught);
    }

    /// Restores the callback frame state before running separately guarded releases.
    pub fn emit_restore_callback(self, emitter: &mut impl Emitter) {
        self.callback.emit_restore(emitter);
    }

    /// Receives a caught callback exception and protects owners during retirement.
    pub fn emit_begin_retirement(self, emitter: &mut impl Emitter) {
        self.scope.begin(emitter);
        exception_state::emit_take_to_frame(emitter, self.pending);
        frame_owners::emit_clear(emitter, self.failed);
    }

    /// Clears each frame slot before invoking its protected release.
    pub fn emit_retire(self, emitter: &mut impl Emitter, owners: &[(usize, &str)]) {
        let result = abi::int_result_reg(emitter);
        let mask = abi::secondary_scratch_reg(emitter);
        for &(offset, entry) in owners {
            frame_owners::emit_guarded_release(emitter, FrameOffset::new(offset), entry, self.pending);
            abi::load_at_offset(emitter, mask, self.failed.bytes());
            match emitter.arch() {
                Arch::AArch64 => emitter.instruction(&format!("orr {result}, {result}, {mask}")), // retain a caught status even when it has no Throwable
                Arch::X86_64 => emitter.instruction(&format!("or {result}, {mask}")), // retain a caught status even when it has no Throwable
            }
            abi::store_at_offset(emitter, result, self.failed.bytes());
        }
    }

    /// Reports an error once, retires caught exceptions and restores the caller's state.
    pub fn emit_finish<E: Emitter>(
        self,
        emitter: &mut E,
        prefix: &str,
        emit_error: impl FnOnce(&mut E),
    ) {
        let error = format!("{prefix}_cleanup_error");
        let discard = format!("{prefix}_discard_exception");
        let done = format!("{prefix}_cleanup_done");
        let result = abi::int_result_reg(emitter);
        abi::load_at_offset(emitter, result, self.failed.bytes());
        abi::emit_branch_if_int_result_nonzero(emitter, &error);
        abi::load_at_offset(emitter, result, self.pending.bytes());
        abi::emit_branch_if_int_result_zero(emitter, &done);
        emitter.label(&error);
        emit_error(emitter);
        emitter.label(&discard);
        abi::load_at_offset(emitter, result, self.pending.bytes());
        abi::emit_branch_if_int_result_zero(emitter, &done);
        frame_owners::emit_guarded_release(emitter, self.pending, "__rt_decref_any", self.pending);
        abi::emit_jump(emitter, &discard);
        emitter.label(&done);
        self.scope.finish(emitter);
        exception_state::emit_restore_from_frame(emitter, self.previous);
    }
}
