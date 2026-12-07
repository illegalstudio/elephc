//! Purpose:
//! Defines the public ABI v4 value layout, tags, statuses and capability flags
//! shared by the compiler, generated C headers and generated Rust bindings.
//!
//! Called from:
//! - `crate::exports::abi` when rendering the v4 header and Rust module.
//! - The generated `lib<stem>.rs` module, which mirrors these constants by value.
//!
//! Key details:
//! - The 16-byte [`Value`] layout is frozen: handle at 0, tag at 8, flags at 12.
//! - [`LAYOUT_HASH`] covers the version, size, alignment, field offsets, tags and
//!   statuses, so a stale binding can reject a library at load time.
//! - The crate is dependency-free and `no_std`; it is a contract, not a runtime.

#![no_std]

pub mod handle;
pub mod hooks;

/// ABI version carried by a v4 library.
pub const ABI_VERSION: u32 = 4;

/// Size of [`Value`] in bytes, frozen for ABI v4.
pub const VALUE_SIZE: usize = 16;

/// Alignment of [`Value`] in bytes, frozen for ABI v4.
pub const VALUE_ALIGN: usize = 8;

/// Stable hash of the v4 value layout, tags and statuses.
pub const LAYOUT_HASH: u64 = compute_layout_hash();

/// One host-visible PHP value.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Value {
    /// Scalar bits, or an opaque handle into the owning context.
    pub handle: u64,
    /// Public [`tag`] value.
    pub tag: u32,
    /// Reserved for future capabilities; must be zero in v4.0.
    pub flags: u32,
}

/// An opaque execution context.
#[repr(C)]
pub struct Context {
    /// Opaque zero-sized marker; hosts only ever hold pointers to it.
    _private: [u8; 0],
}

/// Public value tags.
pub mod tag {
    /// PHP null; the handle is unused.
    pub const NULL: u32 = 0;
    /// Boolean; the handle carries 0 or 1.
    pub const BOOL: u32 = 1;
    /// Signed 64-bit integer.
    pub const INT: u32 = 2;
    /// IEEE-754 double bits.
    pub const FLOAT: u32 = 3;
    /// Handle to a byte string.
    pub const STRING: u32 = 4;
    /// Handle to an ordered PHP array.
    pub const ARRAY: u32 = 5;
    /// Handle to a PHP object.
    pub const OBJECT: u32 = 6;
    /// Handle to a captured Throwable, used by exception accessors.
    pub const EXCEPTION_DETAIL: u32 = 7;
    /// Reserved for callables and host callbacks.
    pub const CALLABLE: u32 = 8;
    /// Reserved for PHP resources.
    pub const RESOURCE: u32 = 9;
    /// Reserved for PHP references.
    pub const REFERENCE: u32 = 10;
    /// Reserved for iterables and generators.
    pub const ITERABLE: u32 = 11;
}

/// Public status codes returned by v4 entry points.
pub mod status {
    /// The call completed and any output ownership transferred.
    pub const OK: i32 = 0;
    /// Required pointers or pointer/length pairs were invalid.
    pub const INVALID_ARGUMENT: i32 = 1;
    /// A supported PHP exception escaped the exported function.
    pub const PHP_EXCEPTION: i32 = 2;
    /// Runtime or output-buffer allocation failed.
    pub const ALLOCATION_FAILURE: i32 = 3;
    /// Another recoverable boundary failure occurred.
    pub const RUNTIME_FAILURE: i32 = 4;
    /// A handle is null, stale or was already released.
    pub const INVALID_HANDLE: i32 = 5;
    /// A handle belongs to another context.
    pub const WRONG_CONTEXT: i32 = 6;
    /// The requested type cannot cross this boundary.
    pub const UNSUPPORTED_TYPE: i32 = 7;
    /// The context is already entered by another execution.
    pub const BUSY: i32 = 8;
    /// Cooperative cancellation was requested and observed.
    pub const CANCELLED: i32 = 9;
    /// The context was destroyed before the call.
    pub const CONTEXT_DESTROYED: i32 = 10;
    /// A host callback returned a non-OK status.
    pub const HOST_CALLBACK_FAILED: i32 = 11;
}

/// Capability bits returned by `elephc_feature_flags`.
pub mod feature {
    /// A process-wide default context exists.
    pub const DEFAULT_CONTEXT: u64 = 1 << 0;
    /// Independent contexts can be created with `elephc_context_new`.
    pub const MULTI_CONTEXT: u64 = 1 << 1;
    /// Contexts can run on separate host threads.
    pub const THREADS: u64 = 1 << 2;
    /// Values can be deep-copied between contexts.
    pub const TRANSFER: u64 = 1 << 3;
    /// Host callbacks can be invoked from PHP.
    pub const HOST_CALLBACKS: u64 = 1 << 4;
    /// Cooperative cancellation is observable.
    pub const CANCELLATION: u64 = 1 << 5;
}

/// FNV-1a offset basis.
const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;

/// FNV-1a prime.
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

/// Frozen field offsets, size, alignment and version mixed into the layout hash.
const LAYOUT_INPUTS: [u64; 6] = [
    ABI_VERSION as u64,
    VALUE_SIZE as u64,
    VALUE_ALIGN as u64,
    0,
    8,
    12,
];

/// Every public tag, in declaration order, mixed into the layout hash.
const TAG_VALUES: [u64; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

/// Every public status, in declaration order, mixed into the layout hash.
const STATUS_VALUES: [u64; 12] = [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11];

/// Mixes one 64-bit word into an FNV-1a hash, least-significant byte first.
const fn fnv_u64(mut hash: u64, value: u64) -> u64 {
    let mut shift = 0;
    while shift < 64 {
        hash ^= (value >> shift) & 0xff;
        hash = hash.wrapping_mul(FNV_PRIME);
        shift += 8;
    }
    hash
}

/// Computes the frozen v4 layout hash.
const fn compute_layout_hash() -> u64 {
    let mut hash = FNV_OFFSET;
    let mut index = 0;
    while index < LAYOUT_INPUTS.len() {
        hash = fnv_u64(hash, LAYOUT_INPUTS[index]);
        index += 1;
    }
    index = 0;
    while index < TAG_VALUES.len() {
        hash = fnv_u64(hash, TAG_VALUES[index]);
        index += 1;
    }
    index = 0;
    while index < STATUS_VALUES.len() {
        hash = fnv_u64(hash, STATUS_VALUES[index]);
        index += 1;
    }
    hash
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::mem::{align_of, offset_of, size_of};

    /// The frozen 16-byte layout must not drift.
    #[test]
    fn value_layout_is_frozen() {
        assert_eq!(size_of::<Value>(), VALUE_SIZE);
        assert_eq!(align_of::<Value>(), VALUE_ALIGN);
        assert_eq!(offset_of!(Value, handle), 0);
        assert_eq!(offset_of!(Value, tag), 8);
        assert_eq!(offset_of!(Value, flags), 12);
    }

    /// The hash is the contract a stale binding compares against.
    #[test]
    fn layout_hash_is_stable() {
        assert_eq!(LAYOUT_HASH, 0xe410_6603_bd2d_127d);
    }

    /// Tags are dense and start at null, so zero-initialized values read as PHP null.
    #[test]
    fn tags_are_dense_from_null() {
        assert_eq!(tag::NULL, 0);
        assert_eq!(tag::ITERABLE, 11);
        assert_eq!(
            [
                tag::NULL,
                tag::BOOL,
                tag::INT,
                tag::FLOAT,
                tag::STRING,
                tag::ARRAY,
                tag::OBJECT,
                tag::EXCEPTION_DETAIL,
                tag::CALLABLE,
                tag::RESOURCE,
                tag::REFERENCE,
                tag::ITERABLE,
            ],
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
        );
    }

    /// v3 statuses keep their values and v4 additions follow them without gaps.
    #[test]
    fn statuses_keep_the_v3_prefix() {
        assert_eq!(status::OK, 0);
        assert_eq!(status::RUNTIME_FAILURE, 4);
        assert_eq!(status::INVALID_HANDLE, 5);
        assert_eq!(status::HOST_CALLBACK_FAILED, 11);
    }

    /// Capability bits are single, non-overlapping flags.
    #[test]
    fn feature_bits_are_distinct() {
        let bits = [
            feature::DEFAULT_CONTEXT,
            feature::MULTI_CONTEXT,
            feature::THREADS,
            feature::TRANSFER,
            feature::HOST_CALLBACKS,
            feature::CANCELLATION,
        ];
        for (index, bit) in bits.iter().enumerate() {
            assert_eq!(*bit, 1 << index);
        }
    }
}
