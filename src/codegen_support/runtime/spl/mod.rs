//! Purpose:
//! Collects runtime helpers for SPL classes whose PHP surface is backed by custom storage.
//! The current module owns the Phase 4 doubly-linked-list family payload layout.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Native state occupies the hidden leading property slots declared by the synthetic
//!   container classes, so user subclasses share these offsets and own properties follow them.

mod doubly_linked_list;
mod fixed_array;
mod native_storage;
pub(super) mod offset_convert;

/// `_class_spl_storage` value of a class backed by `SplFixedArray` storage; 0 means none.
pub(crate) const SPL_STORAGE_KIND_FIXED: usize = 1;

/// `_class_spl_storage` base value of a list-family class; the class's default iterator mode
/// (see [`SPL_ITER_MODE_FIX`]) is added to it.
pub(crate) const SPL_STORAGE_KIND_LIST: usize = 2;

/// `SplDoublyLinkedList::IT_MODE_LIFO`: the LIFO/FIFO iterator-mode bit.
pub(crate) const SPL_ITER_MODE_LIFO: usize = 2;

/// `SPL_DLLIST_IT_FIX`: the internal flag PHP sets on `SplStack`/`SplQueue`, which freezes the
/// LIFO/FIFO bit and appears in `getIteratorMode()` (a fresh `SplStack` reports 6, `SplQueue` 4).
pub(crate) const SPL_ITER_MODE_FIX: usize = 4;

/// Element capacity a list-family object's storage starts with.
const SPL_DLL_INITIAL_CAPACITY: i64 = 4;

/// Byte offset from the SPL doubly-linked-list object header to its internal
/// `Mixed`-pointer storage array field. Used by all DLL mutators and iterators.
pub(crate) const SPL_DLL_STORAGE_OFFSET: usize = 8;

/// Byte offset from the SPL doubly-linked-list object header to its iterator
/// index field (i64). Zero-initialized; incremented by `__rt_spl_dll_next_prev`.
pub(crate) const SPL_DLL_ITER_INDEX_OFFSET: usize = 24;

/// Byte offset from the SPL doubly-linked-list object header to its iterator
/// mode bits field (i64). Encodes LIFO/FIFO and DELETE flags; set by
/// `setIteratorMode` and read by insert/iteration helpers.
pub(crate) const SPL_DLL_ITER_MODE_OFFSET: usize = 40;

/// Byte offset from the SplFixedArray object header to its fixed-size
/// `Mixed`-pointer storage array field.
pub(crate) const SPL_FIXED_STORAGE_OFFSET: usize = 8;

/// Emits all runtime helpers for `SplDoublyLinkedList`, `SplStack`, and `SplQueue`
/// for the target architecture. Routes to either ARM64 or x86_64 emitters.
pub(crate) use doubly_linked_list::emit_doubly_linked_list_runtime;
/// Emits all runtime helpers for `SplFixedArray` for the target architecture.
/// Routes to either ARM64 or x86_64 emitters.
pub(crate) use fixed_array::emit_fixed_array_runtime;
/// Emits the storage installation and clone-separation helpers shared by all containers.
pub(crate) use native_storage::emit_native_storage_runtime;
/// Emits the shared SPL offset conversion and offset TypeError helpers.
pub(crate) use offset_convert::emit_spl_offset_runtime;
/// The type-name rows a rejected SPL offset reports, emitted as `_spl_offset_type_rows`.
pub(crate) use offset_convert::{SPL_FLOAT_STRING_PREFIX, SPL_FLOAT_STRING_SUFFIX, SPL_OFFSET_TYPE_ROWS};
