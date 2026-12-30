//! Purpose:
//! Exposes module-generation catalog reuse without sharing activation-local eval state.
//!
//! Called from:
//! - Generated eval context initialization and native registration ABI wrappers.
//!
//! Key details:
//! - The writable module token is aligned, private to its loaded image and initially zero.
//! - A new generation prevents address reuse after module reload from selecting stale callbacks.
//! - Cached metadata is thread-local and never contains runtime cells or PHP scope state.

use crate::abi::{ElephcEvalContext, ABI_VERSION};
use elephc_memoir::runtime_foreign_owner::{ForeignOpaqueOwner, AccountedForeignOwner, NativeAllocationAccount};

/// Known context allocations exclude child collections and foreign library internals.
pub static TRANSIENT_CONTEXT_MEMORY: NativeAllocationAccount = NativeAllocationAccount::new();
use elephc_memoir::runtime_pointer::load_or_initialize_atomic_u64;
use std::sync::atomic::{AtomicU64, Ordering};

mod deferred;
pub use deferred::{__elephc_eval_context_can_defer_native_catalog,
    __elephc_eval_context_can_flush_without_native_catalog};
#[cfg(not(test))]
pub(super) use deferred::metadata_free_fragment;

static NEXT_CATALOG_GENERATION: AtomicU64 = AtomicU64::new(1);

/// Assigns one process-unique generation to a live module's zero-initialized token.
///
/// # Safety
/// `token` must be null or point to writable, aligned module-lifetime u64 storage.
unsafe fn module_generation(token: *mut u64) -> Option<u64> {
    unsafe {
        load_or_initialize_atomic_u64(token, || {
            NEXT_CATALOG_GENERATION.fetch_update(Ordering::Relaxed, Ordering::Relaxed,
                |value| value.checked_add(1)).ok()
        })
    }
}

/// Allocates a fresh eval context and attaches this thread's cached module metadata.
///
/// # Safety
/// `token` must follow `module_generation`'s storage contract. Registered descriptors,
/// invokers and default factories must remain valid while the module is loaded and
/// while any context using that module remains live.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_context_new_with_native_catalog(
    token: *mut u64,
) -> *mut ElephcEvalContext {
    std::panic::catch_unwind(|| {
        let mut context = super::context::allocate_eval_context();
        if let Some(generation) = unsafe { module_generation(token) } {
            context.use_native_catalog(generation);
        }
        super::context::publish_eval_context(context)
    }).unwrap_or(std::ptr::null_mut())
}

/// Adopts the published context lease for one transient reflection operation.
/// # Safety
/// The token must obey the native catalog ABI's storage and lifetime contract.
pub(super) unsafe fn transient_reflection_context(
    token: *mut u64,
) -> Option<AccountedForeignOwner<'static, ElephcEvalContext>> {
    let context = unsafe { __elephc_eval_context_new_with_native_catalog(token) };
    ForeignOpaqueOwner::new(context, release_transient_reflection_context)
        .map(|owner| TRANSIENT_CONTEXT_MEMORY.track(owner, core::mem::size_of::<ElephcEvalContext>()))
}

/// Retires a temporary context after the reflector has transferred to the caller.
/// # Safety
/// The callback must receive the outstanding initial lease of a transient reflection context.
unsafe extern "C" fn release_transient_reflection_context(context: *mut ElephcEvalContext) {
    // The metadata context has no persistent PHP objects with destructors.
    let _ = unsafe { super::context::__elephc_eval_context_free(context) };
}

/// Reports whether generated code may skip the complete native registration sequence.
///
/// # Safety
/// `ctx` must be null or a live eval context handle on its owning thread.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_context_native_catalog_ready(
    ctx: *mut ElephcEvalContext,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        ctx.as_ref().filter(|context| context.abi_version() == ABI_VERSION)
            .map_or(0, |context| i32::from(context.native_catalog_is_ready()))
    }).unwrap_or(0)
}

/// Publishes a complete catalog before metadata-dependent PHP executes in this context.
///
/// # Safety
/// `ctx` must be null or a live eval context handle on its owning thread.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_context_publish_native_catalog(
    ctx: *mut ElephcEvalContext,
) -> i32 {
    std::panic::catch_unwind(|| unsafe {
        ctx.as_mut().filter(|context| context.abi_version() == ABI_VERSION)
            .map_or(0, |context| i32::from(context.publish_native_catalog()))
    }).unwrap_or(0)
}

/// Marks a failed native registration without changing its existing Boolean ABI result.
///
/// # Safety
/// `ctx` must be null or a live context used by the preceding registration call.
pub(crate) unsafe fn record_registration_result(ctx: *mut ElephcEvalContext, status: i32) -> i32 {
    if status == 0 {
        if let Some(context) = unsafe { ctx.as_mut() } {
            context.fail_native_catalog_registration();
        }
    }
    status
}

/// Records a validated metadata write separately from its legacy insertion/replacement status.
///
/// # Safety
/// `ctx` must be null or the live context used by the preceding registration call.
pub(crate) unsafe fn record_registration_outcome(ctx: *mut ElephcEvalContext, outcome: Option<i32>) -> i32 {
    match outcome {
        Some(status) => status,
        None => unsafe { record_registration_result(ctx, 0) },
    }
}

#[cfg(test)]
mod tests;
