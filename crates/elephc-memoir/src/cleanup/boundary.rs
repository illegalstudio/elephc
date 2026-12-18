//! Purpose:
//! Installs and restores frame-local native exception boundaries around resumable cleanup.
//!
//! Called from:
//! - Callback-driven array helpers and callable invokers that retain temporary owners.
//!
//! Key details:
//! - The caller chooses frame slots and the caught label, while Memoir owns handler geometry.
//! - The active exception is parked before a new handler becomes visible.
//! - Restoration includes the caller's handler link and diagnostic-suppression depth.

use crate::{FrameOffset, Emitter, abi};
use crate::layout::TRY_HANDLER_JMP_BUF_OFFSET;

/// One frame-local cleanup boundary whose handler record lives in caller storage.
#[derive(Clone, Copy)]
pub struct CleanupBoundary {
    handler: FrameOffset,
}

impl CleanupBoundary {
    /// Selects the first byte of the caller's complete try-handler record.
    pub const fn new(handler: FrameOffset) -> Self {
        Self { handler }
    }

    /// Parks and clears the active exception owner before publishing this boundary.
    pub fn emit_park_exception(
        self,
        emitter: &mut impl Emitter,
        previous: FrameOffset,
    ) {
        let result = abi::int_result_reg(emitter);
        crate::exception_state::ACTIVE_EXCEPTION.emit_load(emitter, result);
        abi::store_at_offset(emitter, result, previous.bytes());
        crate::exception_state::ACTIVE_EXCEPTION.emit_clear(emitter);
    }

    /// Saves and publishes the handler record, then branches when native unwinding returns here.
    pub fn emit_install(self, emitter: &mut impl Emitter, caught: &str) {
        let result = abi::int_result_reg(emitter);
        crate::activation_records::emit_save_frame_try_prefix(
            emitter,
            result,
            self.handler.bytes(),
        );
        abi::emit_frame_slot_address(emitter, result, self.handler.bytes());
        crate::activation_records::emit_publish_try_handler(emitter, result);
        abi::emit_frame_slot_address(
            emitter,
            abi::int_arg_reg_name(emitter, 0),
            self.handler.bytes() - TRY_HANDLER_JMP_BUF_OFFSET,
        );
        emitter.save_exception_handler();                                      // retain native cleanup control across a throwing callback
        abi::emit_branch_if_int_result_nonzero(emitter, caught);
    }

    /// Parks the active exception and installs the complete boundary in one operation.
    pub fn emit_install_with_previous(
        self,
        emitter: &mut impl Emitter,
        previous: FrameOffset,
        caught: &str,
    ) {
        self.emit_park_exception(emitter, previous);
        self.emit_install(emitter, caught);
    }

    /// Restores the caller's handler link and diagnostic-suppression depth.
    pub fn emit_restore(self, emitter: &mut impl Emitter) {
        let result = abi::int_result_reg(emitter);
        crate::activation_records::emit_restore_frame_try_handler(
            emitter,
            result,
            self.handler.bytes(),
        );
    }

    /// Resumes a pending throw or restores the previous exception for a normal frame return.
    pub fn emit_restore_or_throw(
        self,
        emitter: &mut impl Emitter,
        pending: FrameOffset,
        previous: FrameOffset,
        frame_bytes: usize,
        success: &str,
    ) {
        let result = emitter.int_result_reg();
        emitter.load_at_offset(result, pending.bytes());
        emitter.emit_branch_if_int_result_zero(success);
        crate::exception_state::emit_resume_with_previous(emitter, pending, previous);
        self.emit_restore(emitter);
        emitter.emit_frame_restore(frame_bytes);
        emitter.emit_jump("__rt_throw_current");

        emitter.label(success);
        crate::exception_state::emit_restore_from_frame(emitter, previous);
        self.emit_restore(emitter);
    }
}
