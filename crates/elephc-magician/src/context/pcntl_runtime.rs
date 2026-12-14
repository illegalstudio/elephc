//! Purpose:
//! Owns Magician's process-global PCNTL handler and dispatch state.
//!
//! Called from:
//! - PCNTL signal builtins and eval-context teardown.
//!
//! Key details:
//! - Signal dispositions are process-global, so callable ownership cannot live
//!   in one transient function-frame eval context.
//! - Contexts referenced by active handlers are detached at frame teardown and
//!   reclaimed after their last reference, or at shutdown if they own PHP statics.

use super::{ElephcEvalContext, EvalPcntlSignalHandler};
use crate::errors::EvalStatus;
use crate::value::RuntimeCellHandle;
use elephc_memoir::runtime_leases::{RuntimeAddressLease, RuntimeAddressLeaseRegistry, RuntimeAddressOwnerList};
use elephc_memoir::runtime_owners::RuntimeAddressOwner;
use std::{cell::RefCell, collections::HashMap};
use std::sync::{Mutex, OnceLock};

/// One process-global eval handler plus the context that owns its callable metadata.
#[derive(Clone, Copy)]
pub(crate) struct EvalPcntlSignalEntry {
    /// Context required to invoke an eval callable; null for integer dispositions.
    pub(crate) context: *mut ElephcEvalContext,
    /// Retained callable or native integer disposition.
    pub(crate) handler: EvalPcntlSignalHandler,
}

/// Active-use lease that prevents a detached handler-owner context from being reclaimed.
pub struct EvalPcntlContextLease(RuntimeAddressLease<ElephcEvalContext>);

impl EvalPcntlContextLease {
    /// Borrows metadata pinned by a live dynamic object without entering PCNTL dispatch ownership.
    pub(crate) fn for_live_dynamic_object(context: *mut ElephcEvalContext) -> Self {
        Self(RuntimeAddressLease::new(context, false))
    }

    /// Returns the pinned context pointer for interpreter dispatch.
    pub(crate) fn context_ptr(&self) -> *mut ElephcEvalContext {
        self.0.address()
    }

    /// Ends the active use and forwards any Throwable from the final context teardown.
    pub(crate) fn finish(mut self, context: &mut ElephcEvalContext) -> Result<(), EvalStatus> {
        if self.0.claim(end_handler_dispatch) {
            finish_detached_context(self.context_ptr(), context)
        } else {
            Ok(())
        }
    }

    /// Retires this lease while carrying an owned pending Throwable through the teardown.
    pub(crate) fn retire(mut self, pending: Option<RuntimeCellHandle>) -> Option<RuntimeCellHandle> {
        if self.0.claim(end_handler_dispatch) {
            // The active-use registry surrendered its last claim to this context.
            unsafe { crate::ffi::context::retire_detached_pcntl_context(self.context_ptr(), pending) }
        } else {
            pending
        }
    }

}

/// Preserves the caller's pending Throwable while finalizing a claimed detached context.
pub(crate) fn finish_detached_context(
    owner: *mut ElephcEvalContext,
    context: &mut ElephcEvalContext,
) -> Result<(), EvalStatus> {
    let pending = context.take_pending_throw();
    let thrown = unsafe { crate::ffi::context::retire_detached_pcntl_context(owner, pending) };
    if let Some(thrown) = thrown {
        context.set_pending_throw(thrown);
        if Some(thrown) != pending {
            return Err(EvalStatus::UncaughtThrowable);
        }
    }
    Ok(())
}

impl Clone for EvalPcntlContextLease {
    /// Adds another active-use reference to the same detached context.
    fn clone(&self) -> Self {
        Self(self.0.renew(|context| {
            pcntl_runtime().lock().is_ok_and(|mut state| {
                state.context_leases.try_acquire(context as usize)
            })
        }))
    }
}

#[cfg(test)]
mod lease_tests {
    use super::*;

    /// Two retentions of the same context add one drainable request owner.
    #[test]
    fn request_shutdown_drains_a_retained_context_once() {
        let mut cell = 0_u64;
        let mut context = Box::new(ElephcEvalContext::new());
        let address = context.as_mut() as *mut ElephcEvalContext;
        context.set_static_local(
            "handler",
            "saved",
            RuntimeCellHandle::from_raw(std::ptr::from_mut(&mut cell).cast()),
        );

        retain_for_request_shutdown(&mut context);
        retain_for_request_shutdown(&mut context);
        assert_eq!(take_request_owner(), Some(address));
        assert_eq!(take_request_owner(), None);
        assert!(!context.release_abi_owner(), "the original frame still owns the context");
        assert!(context.release_abi_owner(), "shutdown releases the last owner");
    }

    /// The last exported lease forwards the detached context's Throwable to its caller.
    #[test]
    fn last_exported_handler_lease_propagates_detached_context_throwable() {
        let mut owner = Box::new(ElephcEvalContext::new());
        let mut cell = 0_u64;
        let thrown = RuntimeCellHandle::from_raw(std::ptr::from_mut(&mut cell).cast());
        owner.set_pending_throw(thrown);
        let context = Box::into_raw(owner);
        let address = context as usize;
        {
            let mut state = pcntl_runtime().lock().unwrap();
            assert!(state.context_leases.try_acquire(address));
        }
        assert!(unsafe { crate::ffi::context::__elephc_eval_context_free(context) }.is_null());
        assert!(pcntl_runtime().lock().unwrap().context_leases.is_detached(address));
        let lease = EvalPcntlContextLease(RuntimeAddressLease::new(context, true));
        let mut caller = ElephcEvalContext::new();
        assert_eq!(lease.clone().finish(&mut caller), Ok(()));
        assert!(caller.take_pending_throw().is_none());
        let mut callback_cell = 0_u64;
        let callback = RuntimeCellHandle::from_raw(std::ptr::from_mut(&mut callback_cell).cast());
        caller
            .pcntl_foreign_callables
            .insert(callback.as_ptr() as usize, callback, lease);
        let retired = caller.release_pcntl_foreign_callables(None, |released, pending| {
            assert_eq!(released, callback);
            assert!(pending.is_none());
            pending
        });
        assert_eq!(retired, Some(thrown));
        assert!(caller.pcntl_foreign_callables.is_empty());
        let state = pcntl_runtime().lock().unwrap();
        assert!(!state.context_leases.is_active(address));
        assert!(!state.context_leases.is_detached(address));
    }

    /// Copying a view owned by a dynamic object never makes it a counted signal-handler lease.
    #[test]
    fn dynamic_object_context_views_do_not_acquire_pcntl_ownership() {
        let mut context = Box::new(ElephcEvalContext::new());
        let pointer = context.as_mut() as *mut ElephcEvalContext;
        let lease = EvalPcntlContextLease::for_live_dynamic_object(pointer);
        let copied = lease.clone();
        assert_eq!(copied.context_ptr(), pointer);
        assert!(!pcntl_runtime().lock().unwrap().context_leases.is_active(pointer as usize));
        drop(copied);
        drop(lease);
        assert!(!pcntl_runtime().lock().unwrap().context_leases.is_active(pointer as usize));
    }
}

impl Drop for EvalPcntlContextLease {
    /// Releases the active-use count and finalizes an otherwise unreferenced detached context.
    fn drop(&mut self) {
        if self.0.claim(end_handler_dispatch) {
            unsafe {
                crate::ffi::context::drop_eval_context_now(self.context_ptr());
            }
        }
    }
}

/// Pointer-free storage used behind the process-global mutex.
struct StoredSignalEntry {
    context: usize,
    disposition: Option<i64>,
    callback: Option<RuntimeAddressOwner>,
}

#[derive(Default)]
struct PcntlRuntimeState {
    handlers: HashMap<i32, StoredSignalEntry>,
    context_leases: RuntimeAddressLeaseRegistry,
    async_signals: bool,
    dispatching: bool,
    fiber_dispatching: bool,
}

static PCNTL_RUNTIME: OnceLock<Mutex<PcntlRuntimeState>> = OnceLock::new();

/// Returns the process-global eval PCNTL registry.
fn pcntl_runtime() -> &'static Mutex<PcntlRuntimeState> {
    PCNTL_RUNTIME.get_or_init(|| Mutex::new(PcntlRuntimeState::default()))
}

/// Returns the active eval-owned handler for one signal.
pub(crate) fn signal_handler(signal: i32) -> Option<EvalPcntlSignalEntry> {
    let state = pcntl_runtime().lock().ok()?;
    stored_to_borrowed_entry(state.handlers.get(&signal)?)
}

/// Returns one handler for dispatch while pinning its owning context until invocation ends.
pub(crate) fn begin_handler_dispatch(signal: i32) -> Option<(EvalPcntlSignalEntry, EvalPcntlContextLease)> {
    let mut state = pcntl_runtime().lock().ok()?;
    let stored = state.handlers.get(&signal)?;
    let context = stored.context;
    let entry = stored_to_borrowed_entry(stored)?;
    if context != 0 && !state.context_leases.try_acquire(context) {
        return None;
    }
    let lease = EvalPcntlContextLease(RuntimeAddressLease::new(entry.context, context != 0));
    Some((entry, lease))
}

/// Pins the detached owner of one handler callable when another eval context invokes it.
pub(crate) fn begin_callable_use(
    callback: RuntimeCellHandle,
    current_context: &ElephcEvalContext,
) -> Option<EvalPcntlContextLease> {
    if let Some(owner) = current_context.pcntl_foreign_callable_owner(callback) {
        return Some(owner.clone());
    }
    let current_context = current_context as *const ElephcEvalContext as usize;
    let mut state = pcntl_runtime().lock().ok()?;
    let context = state
        .handlers
        .values()
        .find(|entry| {
            entry.callback.as_ref().is_some_and(|owner| owner.matches(callback))
                && entry.context != 0
                && entry.context != current_context
        })?
        .context;
    if !state.context_leases.try_acquire(context) {
        return None;
    }
    Some(EvalPcntlContextLease(RuntimeAddressLease::new(
        context as *mut ElephcEvalContext, true,
    )))
}

/// Returns whether one runtime cell is retained as an eval PCNTL handler callable.
pub(crate) fn is_handler_callable(callback: RuntimeCellHandle) -> bool {
    pcntl_runtime()
        .lock()
        .map(|state| {
            state
                .handlers
                .values()
                .any(|entry| entry.callback.as_ref().is_some_and(|owner| owner.matches(callback))
                    && entry.context != 0)
        })
        .unwrap_or(false)
}

/// Replaces one eval-owned process handler and returns the prior retained entry.
pub(crate) fn replace_signal_handler(
    signal: i32,
    context: *mut ElephcEvalContext,
    handler: EvalPcntlSignalHandler,
) -> Option<EvalPcntlSignalEntry> {
    let stored = match handler {
        EvalPcntlSignalHandler::Disposition(disposition) => StoredSignalEntry {
            context: 0,
            disposition: Some(disposition),
            callback: None,
        },
        EvalPcntlSignalHandler::Callable(callback) => StoredSignalEntry {
            context: context as usize,
            disposition: None,
            callback: Some(RuntimeAddressOwner::new(callback)),
        },
    };
    let mut state = pcntl_runtime().lock().ok()?;
    state
        .handlers
        .insert(signal, stored)
        .and_then(stored_into_entry)
}

/// Marks a frame-owned context as detached when an active signal handler still references it.
///
/// Returns true when teardown must defer dropping the context.
pub(crate) fn defer_context_free(context: *mut ElephcEvalContext) -> bool {
    if context.is_null() {
        return false;
    }
    let context = context as usize;
    let Ok(mut state) = pcntl_runtime().lock() else {
        return false;
    };
    let referenced = state.handlers.values().any(|entry| entry.context == context);
    state.context_leases.defer_if_referenced(context, referenced)
}

/// Claims a detached context after replacement removed its last signal-handler reference.
pub(crate) fn take_collectable_context(context: *mut ElephcEvalContext) -> bool {
    if context.is_null() {
        return false;
    }
    let context = context as usize;
    let Ok(mut state) = pcntl_runtime().lock() else {
        return false;
    };
    let referenced = state.handlers.values().any(|entry| entry.context == context);
    state.context_leases.take_if_unreferenced(context, referenced)
}

/// Unpins an invoked handler context and claims it when no registration still references it.
fn end_handler_dispatch(context: *mut ElephcEvalContext) -> bool {
    if context.is_null() {
        return false;
    }
    let context = context as usize;
    let Ok(mut state) = pcntl_runtime().lock() else {
        return false;
    };
    let referenced = state.handlers.values().any(|entry| entry.context == context);
    state.context_leases.release_and_take_if_unreferenced(context, referenced)
}

/// Queries or changes automatic eval signal dispatch and returns its previous state.
pub(crate) fn update_async_signals(enabled: Option<bool>) -> bool {
    let Ok(mut state) = pcntl_runtime().lock() else {
        return false;
    };
    let previous = state.async_signals;
    if let Some(enabled) = enabled {
        state.async_signals = enabled;
    }
    previous
}

/// Returns whether automatic eval signal dispatch is enabled process-wide.
pub(crate) fn async_signals() -> bool {
    pcntl_runtime()
        .lock()
        .map(|state| state.async_signals)
        .unwrap_or(false)
}

/// Enters the process-global non-reentrant eval signal-dispatch region.
pub(crate) fn begin_dispatch() -> bool {
    let Ok(mut state) = pcntl_runtime().lock() else {
        return false;
    };
    if state.dispatching {
        false
    } else {
        state.dispatching = true;
        true
    }
}

/// Leaves the process-global eval signal-dispatch region.
pub(crate) fn end_dispatch() {
    if let Ok(mut state) = pcntl_runtime().lock() {
        state.dispatching = false;
    }
}

/// Publishes whether the interpreter is currently invoking a PCNTL handler.
pub(crate) fn set_fiber_dispatching(active: bool) {
    if let Ok(mut state) = pcntl_runtime().lock() {
        state.fiber_dispatching = active;
    }
}

/// Returns whether Magician must reject a Fiber context switch during signal dispatch.
pub(crate) fn fiber_dispatching() -> bool {
    pcntl_runtime()
        .lock()
        .map(|state| state.fiber_dispatching)
        .unwrap_or(false)
}

/// Converts pointer-free registry storage back into an interpreter-facing entry.
fn stored_to_borrowed_entry(stored: &StoredSignalEntry) -> Option<EvalPcntlSignalEntry> {
    let handler = match stored.disposition {
        Some(disposition) => EvalPcntlSignalHandler::Disposition(disposition),
        None => EvalPcntlSignalHandler::Callable(stored.callback.as_ref()?.borrowed()),
    };
    Some(EvalPcntlSignalEntry {
        context: stored.context as *mut ElephcEvalContext,
        handler,
    })
}

/// Transfers a detached process-registry owner back to interpreter cleanup.
fn stored_into_entry(stored: StoredSignalEntry) -> Option<EvalPcntlSignalEntry> {
    let handler = match stored.disposition {
        Some(disposition) => EvalPcntlSignalHandler::Disposition(disposition),
        None => EvalPcntlSignalHandler::Callable(stored.callback?.into_owned()),
    };
    Some(EvalPcntlSignalEntry {
        context: stored.context as *mut ElephcEvalContext,
        handler,
    })
}

/// Heap contexts with PHP declaration cells that must survive handler replacement.
#[derive(Default)]
struct RequestOwners {
    contexts: RuntimeAddressOwnerList,
    shutting_down: bool,
}

thread_local! {
    static REQUEST_OWNERS: RefCell<RequestOwners> = RefCell::new(RequestOwners::default());
}

/// Adds one request lease so losing the final handler does not destroy its PHP statics.
pub(crate) fn retain_for_request_shutdown(context: &mut ElephcEvalContext) {
    if !context.has_pcntl_request_cells() {
        return;
    }
    let address = context as *mut ElephcEvalContext as usize;
    REQUEST_OWNERS.with(|owners| {
        let mut owners = owners.borrow_mut();
        if !owners.shutting_down && !owners.contexts.contains(address)
            && context.retain_abi_owner().is_ok()
        {
            let inserted = owners.contexts.insert_unique(address);
            debug_assert!(inserted);
        }
    });
}

/// Enters the terminal shutdown path once, before any signal callback owners are released.
#[cfg(not(test))]
pub(crate) fn begin_request_shutdown() -> bool {
    REQUEST_OWNERS.with(|owners| {
        !std::mem::replace(&mut owners.borrow_mut().shutting_down, true)
    })
}

/// Reports whether collected resource edges are in terminal request cleanup.
#[cfg(not(test))]
pub(crate) fn request_shutdown_started() -> bool {
    REQUEST_OWNERS.with(|owners| owners.borrow().shutting_down)
}

/// Detaches one request lease for release while its context registries are still live.
pub(crate) fn take_request_owner() -> Option<*mut ElephcEvalContext> {
    REQUEST_OWNERS.with(|owners| {
        owners.borrow_mut().contexts.pop().map(|address| address as *mut ElephcEvalContext)
    })
}

/// Detaches one registration and disables automatic eval dispatch during request shutdown.
#[cfg(not(test))]
pub(crate) fn take_shutdown_handler() -> Option<(i32, EvalPcntlSignalEntry)> {
    let mut state = pcntl_runtime().lock().ok()?;
    state.async_signals = false;
    let signal = *state.handlers.keys().min()?;
    let stored = state.handlers.remove(&signal)?;
    stored_into_entry(stored).map(|entry| (signal, entry))
}
