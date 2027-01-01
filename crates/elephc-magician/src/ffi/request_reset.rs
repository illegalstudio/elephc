//! Purpose:
//! Ends one web request for the eval bridge: retires the contexts it left behind and empties
//! every process-wide registry that holds its declarations or its heap addresses.
//!
//! Called from:
//! - The generated `__rt_web_reset`, right before the request heap arena is wiped.
//!
//! Key details:
//! - A request normally frees its contexts in the handler epilogue. One that ends through
//!   `exit()` or a fatal skips part of it, so a context can still be registered here.
//! - A context held by a PCNTL signal handler outlives the request and is left alone.
//! - The registries are keyed by addresses the arena reuses: an entry that survived would answer
//!   for an unrelated value of the next request.
//! - A command line program never calls this: its process is its only request.

use crate::context::ElephcEvalContext;

/// Forgets the eval state of the request that just ended.
///
/// Classes, interfaces, traits, enums and aliases declared by `eval()` are undeclared, so the
/// next request can declare them again as it does under any PHP server.
///
/// # Safety
/// No frame of the previous request may still run, and the request heap must still be valid.
#[no_mangle]
pub unsafe extern "C" fn __elephc_eval_request_reset() {
    let _ = std::panic::catch_unwind(|| {
        for context in crate::context::live_native_contexts() {
            unsafe { retire_context(context) };
        }
        crate::context::reset_request_registries();
        crate::context::reset_reference_properties();
        crate::ffi::dynamic_destructors::reset_dynamic_object_contexts();
        crate::ffi::array_references::reset_array_reference_cells();
        crate::interpreter::reset_unset_superglobals();
        #[cfg(not(test))]
        {
            crate::ffi::ob_handlers::reset_ob_handlers();
            crate::runtime_hooks::reset_object_owners();
        }
        // A context kept for a signal handler still names the files of its declarations.
        if crate::context::live_native_contexts().is_empty() {
            unsafe { crate::diagnostic_site::release_request_names() };
        }
    });
}

/// Reclaims one context whose owners all belonged to the finished request.
///
/// # Safety
/// `context` must be a live registered context that no running frame uses.
unsafe fn retire_context(context: *mut ElephcEvalContext) {
    if crate::context::pcntl_runtime::defer_context_free(context) {
        return;
    }
    let Some(live) = (unsafe { context.as_mut() }) else {
        return;
    };
    live.forget_abi_owners();
    unsafe { crate::ffi::context::drop_eval_context_now(context) };
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A context left behind by `exit()` is reclaimed, and what it registered is forgotten.
    #[test]
    fn request_reset_reclaims_abandoned_contexts_and_their_objects() {
        let context = unsafe { crate::ffi::context::__elephc_eval_context_new() };
        assert!(crate::context::live_native_contexts().contains(&context));
        crate::ffi::dynamic_destructors::register_dynamic_object_context(0x51e7, context);
        assert!(crate::ffi::dynamic_destructors::dynamic_object_owner_context(0x51e7).is_some());

        unsafe { __elephc_eval_request_reset() };

        assert!(!crate::context::live_native_contexts().contains(&context));
        assert!(crate::ffi::dynamic_destructors::dynamic_object_owner_context(0x51e7).is_none());
    }
}
