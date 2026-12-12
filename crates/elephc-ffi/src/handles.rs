//! Purpose:
//! Registry of every live bridge handle (context, CData box, call builder, in-flight callback)
//! so a handle crossing the C ABI is checked before it is ever dereferenced.
//!
//! Called from:
//! - `crate::context` (contexts and CData boxes), `crate::abi` (call builders), and
//!   `crate::callback` (in-flight callback calls).
//!
//! Key details:
//! - Handles are raw box addresses, so an integer forged on the PHP side (for example through a
//!   crafted `unserialize()` payload) would otherwise be cast straight to a pointer. A handle is
//!   accepted only if it was registered here with the expected kind and not yet forgotten.
//! - The registry is one process-wide `RwLock<HashMap>`: lookups are O(1), shared between
//!   threads, and never hand out references into the map.
//! - A handle freed and then reallocated at the same address is live again; the registry detects
//!   forged, misaligned, wrong-kind and stale-until-reuse handles, not address reuse.

use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

/// The kind of object a registered handle points at.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandleKind {
    /// A `Box<FfiContext>` opened by `FFI::cdef()` / `FFI::load()`.
    Context,
    /// A `Box<CData>` allocated, viewed, or returned by the bridge.
    CData,
    /// A `Box<CallBuilder>` for one in-progress C call.
    Call,
    /// A `Box<CallbackCall>` for one in-flight C-to-PHP callback.
    Callback,
}

/// Returns the process-wide registry mapping live handle addresses to their kind.
fn registry() -> &'static RwLock<HashMap<usize, HandleKind>> {
    static REGISTRY: OnceLock<RwLock<HashMap<usize, HandleKind>>> = OnceLock::new();
    REGISTRY.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Records `handle` as a live object of `kind`.
pub fn register(kind: HandleKind, handle: usize) {
    registry()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .insert(handle, kind);
}

/// Returns whether `handle` is a registered, still-live object of `kind`.
pub fn is_live(kind: HandleKind, handle: usize) -> bool {
    handle != 0
        && registry()
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(&handle)
            .is_some_and(|found| *found == kind)
}

/// Removes `handle` from the registry; returns false when it was not live as `kind`.
///
/// A false return means the caller must not free the memory: the handle is forged, of another
/// kind, or already released.
pub fn forget(kind: HandleKind, handle: usize) -> bool {
    let mut guard = registry()
        .write()
        .unwrap_or_else(|poisoned| poisoned.into_inner());
    if guard.get(&handle) == Some(&kind) {
        guard.remove(&handle);
        true
    } else {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A registered handle is live only as its own kind, and only until it is forgotten.
    #[test]
    fn registered_handles_are_kind_checked_and_forgotten() {
        let handle = Box::into_raw(Box::new(0u64)) as usize;
        assert!(!is_live(HandleKind::CData, handle));
        register(HandleKind::CData, handle);
        assert!(is_live(HandleKind::CData, handle));
        assert!(!is_live(HandleKind::Context, handle));
        assert!(!forget(HandleKind::Context, handle));
        assert!(forget(HandleKind::CData, handle));
        assert!(!is_live(HandleKind::CData, handle));
        assert!(!forget(HandleKind::CData, handle));
        drop(unsafe { Box::from_raw(handle as *mut u64) });
    }

    /// Zero, misaligned, and arbitrary integers are never live.
    #[test]
    fn forged_integers_are_never_live() {
        for forged in [0usize, 1, 0x1337, 4919, 0xdead_beef, usize::MAX] {
            assert!(!is_live(HandleKind::Context, forged));
            assert!(!is_live(HandleKind::CData, forged));
            assert!(!is_live(HandleKind::Call, forged));
            assert!(!is_live(HandleKind::Callback, forged));
            assert!(!forget(HandleKind::CData, forged));
        }
    }
}
