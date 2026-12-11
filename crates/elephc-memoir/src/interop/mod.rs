//! Purpose:
//! Collects memory storage helpers used at native interoperability boundaries.
//!
//! Called from:
//! - Compiler pointer and zval runtime orchestration.
//!
//! Key details:
//! - These emit assembly inside the compiler and add no target-program library.

pub mod c_strings;
pub mod exported_bytes;
pub mod glob_storage;
pub mod locale_handle;
pub mod raw_pointers;
pub mod serializable;
pub mod zval;

pub mod cstr_scratch;
pub mod replacement_owners;

mod native_array_slots;
mod native_object_slot;
pub mod native_variable;

/// C support compiled into the existing Zend adapter translation unit.
pub const HOSTED_ACTIVATION_IMAGE_SUPPORT: &str = include_str!("hosted_activation_image.c");

/// Bounded transport allocation support for the generated Zend adapter.
pub const HOSTED_TRANSPORT_STORAGE_SUPPORT: &str = include_str!("hosted_transport_storage.c");

/// Pointer-index storage for the generated Zend adapter's object identities.
pub const HOSTED_OBJECT_INDEX_SUPPORT: &str = include_str!("hosted_object_index.c");

/// Zend object identity and value ownership for the generated adapter.
pub const HOSTED_OBJECT_OWNERS_SUPPORT: &str = include_str!("hosted_object_owners.c");

/// Native activation and exception-record retirement for the generated Zend adapter.
pub const HOSTED_RETIREMENT_SUPPORT: &str = include_str!("hosted_retirement.c");
