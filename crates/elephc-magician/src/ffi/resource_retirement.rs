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
use std::sync::{Mutex, OnceLock};

static RESOURCES: OnceLock<Mutex<WeakResourceCells>> = OnceLock::new();

/// Binds the canonical resource cell without retaining it or creating another owner.
pub(crate) fn register(cell: RuntimeCellHandle, context: *const ElephcEvalContext) {
    register_cell(cell, context, None);
}

/// Binds the id-less payload used when another eval expression resolves the same handle.
pub(crate) fn register_inert(
    cell: RuntimeCellHandle, context: *const ElephcEvalContext, payload: i64,
) {
    register_cell(cell, context, Some(payload));
    #[cfg(feature = "curl")]
    runtime_hooks::install_eval_owner_hooks();
}

/// Installs the retirement adapter and tracks the new cell without retaining it.
fn register_cell(
    cell: RuntimeCellHandle, context: *const ElephcEvalContext, payload: Option<i64>,
) {
    let registry = RESOURCES.get_or_init(|| Mutex::new(WeakResourceCells::default()));
    registry.lock().unwrap_or_else(|error| error.into_inner())
        .register(cell.as_ptr() as u64, context as usize, payload);
    runtime_hooks::install_resource_retire_hook(retire as *const () as usize);
}

/// Borrows the existing cell while its owner is active in the generated runtime.
pub(crate) fn inert_cell(payload: i64, context: *const ElephcEvalContext) -> Option<RuntimeCellHandle> {
    let registry = RESOURCES.get()?.lock().unwrap_or_else(|error| error.into_inner());
    let cell = registry.canonical_cell(payload, context as usize)? as *mut RuntimeCell;
    Some(RuntimeCellHandle::from_raw(cell).borrowed())
}

/// Returns a borrowed outgoing cell while the owning foreign handle is live.
#[cfg(feature = "curl")]
pub(crate) fn gc_child(cell: u64, index: usize) -> Option<RuntimeCellHandle> {
    let (context, payload) = RESOURCES.get()?.lock().unwrap_or_else(|error| error.into_inner())
        .inert_owner(cell)?;
    let context = unsafe { (context as *const ElephcEvalContext).as_ref()? };
    context.stream_resources().curl_owned_child(payload, index)
}

/// Clears an explicit close before the cell's payload is replaced with its PHP id.
pub(crate) fn unregister(cell: RuntimeCellHandle, context: *const ElephcEvalContext) {
    if let Some(registry) = RESOURCES.get() {
        registry.lock().unwrap_or_else(|error| error.into_inner())
            .clear_if_owned(cell.as_ptr() as u64, context as usize);
    }
}

/// Removes registrations before their eval context's allocation can be reused.
pub(crate) fn unregister_context(context: *mut ElephcEvalContext) {
    if let Some(registry) = RESOURCES.get() {
        registry.lock().unwrap_or_else(|error| error.into_inner()).untrack_context(context as usize);
    }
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
    let owner = RESOURCES.get().and_then(|registry| {
        registry.lock().unwrap_or_else(|error| error.into_inner()).take(cell as u64)
    });
    let Some(owner) = owner else { return Ok(()); };
    let context = unsafe { &mut *(owner as *mut ElephcEvalContext) };
    if context.abi_version() != ABI_VERSION { return Ok(()); }
    let mut values = ElephcRuntimeOps::with_context(context);
    let cell = RuntimeCellHandle::from_raw(cell).borrowed();
    let resource = values.raw_value_word(cell)? as i64;
    let previous = RuntimeOwnerSlot::empty();
    previous.replace(context.take_pending_throw());
    runtime_hooks::owner_frames::with_runtime_owners(&previous, || {
        let result = retire_payload(resource, context, &mut values);
        let result = match result {
            Err(EvalStatus::UncaughtThrowable) => (|| {
                let thrown = context.take_pending_throw().ok_or(EvalStatus::RuntimeFatal)?;
                let thrown = if thrown.is_borrowed() { values.retain(thrown)? } else { thrown };
                output.publish(thrown);
                Ok(())
            })(),
            result => result,
        };
        if let Some(previous) = previous.take_optional() {
            context.set_pending_throw(previous);
        }
        result
    })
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
