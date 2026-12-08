//! Purpose:
//! Converts null native bridge results into pending Throwable state and schedules
//! escaped native exceptions for eval catch handling.
//!
//! Called from:
//! - Runtime method and constructor bridge operations.
//!
//! Key details:
//! - Null without a pending Throwable remains a runtime fatal error.

use super::*;
#[cfg(not(test))]
use crate::runtime_hooks::owner_frames::{RuntimeOwnerSlot, with_runtime_owners};

#[cfg(not(test))]
impl ElephcRuntimeOps {
    /// Propagates a protected native cleanup status through eval's throwable state.
    pub(super) fn handle_native_cleanup_status(&self, status: u64) -> Result<(), EvalStatus> {
        match status {
            0 => Ok(()),
            2 => {
                let thrown = self.take_pending_native_throwable().ok_or(EvalStatus::RuntimeFatal)?;
                self.schedule_pending_throw(thrown)?;
                Err(EvalStatus::UncaughtThrowable)
            }
            _ => Err(EvalStatus::RuntimeFatal),
        }
    }

    /// Keeps an argument owner visible while adopting a result, then detaches it before release.
    pub(super) fn finish_native_call_releasing(
        &mut self,
        result: *mut RuntimeCell,
        arguments: impl FnOnce() -> RuntimeCellHandle,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        let outcome = self.handle_native_call_result(result).map(RuntimeOwnerSlot::new);
        // The native result already owns its lease while argument destruction can suspend.
        // Its actual slot must remain an edge of this activation until it is transferred.
        with_runtime_owners(&outcome.as_ref().ok(), || {
            if let Err(status) = self.release_cells([arguments()]) {
                if let Ok(value) = &outcome {
                    self.release_cells([value.take()])?;
                }
                return Err(status);
            }
            match &outcome {
                Ok(value) => Ok(value.take()),
                Err(status) => Err(*status),
            }
        })
    }

    /// Converts a generated native method-call result into an eval result status.
    pub(super) fn handle_native_call_result(
        &self,
        result: *mut RuntimeCell,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        self.adopt_native_call_result((!result.is_null()).then(|| RuntimeCellHandle::from_raw(result)))
    }

    /// Adopts an ABI owner slot or forwards the native exception that prevented publication.
    pub(super) fn adopt_native_call_result(
        &self,
        result: Option<RuntimeCellHandle>,
    ) -> Result<RuntimeCellHandle, EvalStatus> {
        if let Some(result) = result {
            return Ok(result);
        }
        let thrown = self.take_pending_native_throwable().ok_or(EvalStatus::RuntimeFatal)?;
        self.schedule_pending_throw(thrown)?;
        Err(EvalStatus::UncaughtThrowable)
    }

    /// Takes the owned Throwable box transferred by a generated native call boundary.
    pub(super) fn take_pending_native_throwable(&self) -> Option<RuntimeCellHandle> {
        let thrown = unsafe { __elephc_eval_value_take_pending_throwable() };
        if thrown.is_null() {
            None
        } else {
            Some(RuntimeCellHandle::from_raw(thrown))
        }
    }

    /// Schedules a native Throwable so eval's ordinary catch machinery can handle it.
    pub(in crate::runtime_hooks) fn schedule_pending_throw(
        &self,
        thrown: RuntimeCellHandle,
    ) -> Result<(), EvalStatus> {
        let Some(context) =
            (unsafe { (self.context as *mut crate::abi::ElephcEvalContext).as_mut() })
        else {
            let mut unpublished = Some(thrown);
            while let Some(owner) = unpublished {
                unpublished = crate::runtime_hooks::release::release_native_cells([owner], None);
            }
            return Err(EvalStatus::RuntimeFatal);
        };
        context.set_pending_throw(thrown);
        Ok(())
    }
}
