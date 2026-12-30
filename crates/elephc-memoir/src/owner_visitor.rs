//! Purpose:
//! Defines the collector callback ABI for visiting exact runtime owner slots.
//!
//! Called from:
//! - Native eval-scope visitor emission and Magician suspended-scope traversal.
//!
//! Key details:
//! - The callback borrows an immobile pointer field and never receives ownership.
//! - Ordinary boxed Mixed owners use descriptor tag zero on both sides of the ABI.

/// Collector descriptor for one ordinary boxed Mixed owner slot.
pub const MIXED_OWNER_DESCRIPTOR: u64 = 0;

/// Pure collector callback over one stable runtime owner field.
#[cfg(feature = "runtime")]
pub type RuntimeOwnerVisitor = unsafe extern "C" fn(
    *const *mut crate::runtime_owners::RuntimeCell,
    u64,
    *mut core::ffi::c_void,
);
