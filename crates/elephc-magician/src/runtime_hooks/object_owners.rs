//! Purpose:
//! Keeps eval closure receiver owners visible to native GC without adding PHP properties.
//!
//! Called from:
//! - Closure construction through RuntimeValueOps and native collector/free callbacks.
//!
//! Key details:
//! - Entries own retained Mixed cells, not external GC roots.
//! - The runtime visits these edges and removes them before recursive child release.
//! - No eval context pointer is needed, so object release may outlive eval teardown.

use super::{ElephcRuntimeOps, EvalStatus, RuntimeCell, RuntimeCellHandle};
use crate::interpreter::RuntimeValueOps;
use elephc_memoir::object_owners;
use elephc_memoir::runtime_owner_frame::attach_object_children;
use super::owner_frames::host_owner_frame_hooks;

/// Acquires one owner for every child and transfers those owners into the native object's lifetime.
pub(super) fn retain_object_children(
    values: &mut ElephcRuntimeOps,
    object: RuntimeCellHandle,
    children: &[RuntimeCellHandle],
) -> Result<(), EvalStatus> {
    if children.is_empty() { return Ok(()); }
    let identity = values.object_identity(object)?;
    // The host hooks trace the current Fiber and release consumes each detached owner batch.
    unsafe {
        attach_object_children(
            identity,
            children,
            host_owner_frame_hooks(),
            values,
            |values, child| values.retain(child),
            ElephcRuntimeOps::release_owner_batch,
            EvalStatus::RuntimeFatal,
        )
    }
}

/// Returns one borrowed child cell address, or zero once the edge list is exhausted.
pub(super) extern "C" fn object_gc_child(identity: u64, index: u64) -> usize {
    std::panic::catch_unwind(|| {
        let index = usize::try_from(index).ok()?;
        let tag = elephc_memoir::owner_layout::GC_RESOURCE_CELL_TAG;
        let child = if identity & tag == 0 {
            object_owners::child(identity, index)
        } else {
            crate::ffi::resource_retirement::gc_child(identity & !tag, index)
        };
        child.map(|child| child.as_ptr() as usize)
    }).ok().flatten().unwrap_or(0)
}

/// Releases every detached child, returning an owned Throwable only after Rust cleanup has finished.
pub(super) extern "C" fn release_object_children(identity: u64) -> *mut RuntimeCell {
    std::panic::catch_unwind(|| {
        let children = object_owners::take(identity);
        let thrown = super::release::release_native_owner_batch(
            children.unwrap_or_default(),
            None,
        );
        crate::ffi::dynamic_destructors::forget_released_object(identity);
        thrown.map_or(std::ptr::null_mut(), RuntimeCellHandle::as_ptr)
    }).unwrap_or(std::ptr::null_mut())
}
