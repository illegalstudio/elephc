//! Purpose:
//! Reconnects a dying eval resource cell to the context that owns its handle.
//!
//! Called from:
//! - Native Mixed deep release and eval resource creation.
//!
//! Key details:
//! - Registration is weak and detached before any PHP callback can reenter.
//! - Exceptions cross the C boundary as an owned boxed Throwable.

use crate::abi::{ABI_VERSION, ElephcEvalContext};
use crate::errors::EvalStatus;
use crate::interpreter::{RuntimeValueOps, retire_eval_resource};
use crate::runtime_hooks::{self, ElephcRuntimeOps};
use crate::value::{RuntimeCell, RuntimeCellHandle};
use elephc_memoir::{
    resource_cells::WeakResourceCells,
    runtime_owner_out::RuntimeOwnerOut,
    runtime_owners::RuntimeOwnerSlot,
};
use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};

static RESOURCES: OnceLock<Mutex<WeakResourceCells>> = OnceLock::new();

/// Binds the canonical resource cell without retaining it or creating another owner.
pub(crate) fn register(cell: RuntimeCellHandle, context: *const ElephcEvalContext, payload: i64) {
    let registry = RESOURCES.get_or_init(|| Mutex::new(WeakResourceCells::default()));
    registry.lock().unwrap_or_else(|error| error.into_inner())
        .register(cell.as_ptr() as u64, context as usize, payload);
    runtime_hooks::install_resource_retire_hook(retire as *const () as usize);
    runtime_hooks::install_eval_owner_hooks();
}

/// Borrows the existing cell while its owner is active in the generated runtime.
pub(crate) fn inert_cell(payload: i64, context: *const ElephcEvalContext) -> Option<RuntimeCellHandle> {
    let registry = RESOURCES.get()?.lock().unwrap_or_else(|error| error.into_inner());
    let cell = registry.canonical_cell(payload, context as usize)? as *mut RuntimeCell;
    Some(RuntimeCellHandle::from_raw(cell).borrowed())
}

/// Returns a borrowed outgoing cell while the owning foreign handle is live.
pub(crate) fn gc_child(cell: u64, index: usize) -> Option<RuntimeCellHandle> {
    let (context, payload) = RESOURCES.get()?.lock().unwrap_or_else(|error| error.into_inner())
        .owner(cell)?;
    let context = unsafe { (context as *const ElephcEvalContext).as_ref()? };
    context.stream_resources().owned_child(payload, index, crate::context::pcntl_runtime::request_shutdown_started())
}

/// Borrows the live owner of a payload while the caller holds its resource cell.
pub(crate) fn origin(payload: i64) -> Option<*mut ElephcEvalContext> {
    if payload < elephc_memoir::resource_payload::EVAL_RESOURCE_PAYLOAD_BASE {
        return None;
    }
    let registry = RESOURCES.get()?.lock().unwrap_or_else(|error| error.into_inner());
    registry.origin(payload).map(|address| address as *mut ElephcEvalContext)
}

/// Lists the resource payloads whose canonical cells still own their records.
pub(crate) fn live_payloads(context: *const ElephcEvalContext) -> HashSet<i64> {
    RESOURCES.get().map(|registry| {
        registry.lock().unwrap_or_else(|error| error.into_inner()).live_payloads(context as usize)
    }).unwrap_or_default()
}

/// Reports whether an escaped cell still uses the context's teardown adapter.
pub(crate) fn has_live_cells(context: *const ElephcEvalContext) -> bool {
    RESOURCES.get().is_some_and(|registry| {
        registry.lock().unwrap_or_else(|error| error.into_inner()).has_context(context as usize)
    })
}

/// Finishes one recorded resource close without unwinding through native or Rust foreign frames.
unsafe extern "C" fn retire(cell: *mut RuntimeCell, throwable: *mut *mut RuntimeCell) {
    match std::panic::catch_unwind(|| unsafe { retire_inner(cell, throwable) }) {
        Ok(Ok(())) => {}
        Ok(Err(_)) | Err(_) => {
            let mut values = ElephcRuntimeOps::new();
            let _ = values.fatal("Fatal error: eval() resource cleanup failed");
            std::process::abort();
        }
    }
}

/// Detaches the weak owner and forwards a new exception to the protected native cleanup.
unsafe fn retire_inner(
    cell: *mut RuntimeCell, throwable: *mut *mut RuntimeCell,
) -> Result<(), EvalStatus> {
    let output = unsafe { RuntimeOwnerOut::prepare(throwable) }.ok_or(EvalStatus::RuntimeFatal)?;
    let registration = RESOURCES.get().and_then(|registry| {
        let mut registry = registry.lock().unwrap_or_else(|error| error.into_inner());
        let owner = registry.owner(cell as u64)?;
        registry.take(cell as u64);
        Some(owner)
    });
    let Some((owner, resource)) = registration else { return Ok(()); };
    let context_ptr = owner as *mut ElephcEvalContext;
    let context = unsafe { &mut *context_ptr };
    if context.abi_version() != ABI_VERSION { return Ok(()); }
    // Reentrant closes can remove the last other cell while this callback still uses the context.
    context.retain_abi_owner()?;
    let mut values = ElephcRuntimeOps::with_context(context);
    let previous = RuntimeOwnerSlot::empty();
    previous.replace(context.take_pending_throw());
    let result = runtime_hooks::owner_frames::with_runtime_owners(&previous, || {
        let result = retire_payload(resource, context, &mut values);
        let result = match result {
            Err(EvalStatus::UncaughtThrowable) => (|| {
                let thrown = context.take_pending_throw().ok_or(EvalStatus::RuntimeFatal)?;
                if thrown.is_borrowed() { values.retain(thrown).map(Some) } else { Ok(Some(thrown)) }
            })(),
            result => result.map(|()| None),
        };
        if let Some(previous) = previous.take_optional() {
            context.set_pending_throw(previous);
        }
        result
    });
    let pending = unsafe { super::context::release_eval_context(context_ptr, result.as_ref().ok().copied().flatten()) };
    if let Some(thrown) = pending {
        output.publish(thrown);
    }
    result.map(|_| ())
}

/// Retires a registered foreign handle before any remaining PHP owners are released.
fn retire_payload(
    resource: i64, context: &mut ElephcEvalContext, values: &mut ElephcRuntimeOps,
) -> Result<(), EvalStatus> {
    if context.stream_resources_mut().retire_hash_context(resource) {
        return Ok(());
    }
    #[cfg(feature = "curl")]
    if let Some(owners) = context.stream_resources_mut().retire_curl_handle(resource) {
        if let Some(thrown) = runtime_hooks::release::release_native_owner_batch(owners, None) {
            context.set_pending_throw(thrown);
            return Err(EvalStatus::UncaughtThrowable);
        }
        return Ok(());
    }
    retire_eval_resource(resource, context, values)
}
