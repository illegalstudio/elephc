//! Purpose:
//! Defines the internal hook table a generated runtime installs for the host ABI bridge.
//!
//! Called from:
//! - `elephc-host-abi-runtime` when it needs to box, inspect or release a PHP value.
//! - The generated runtime bootstrap once `--emit-abi 4` is wired.
//!
//! Key details:
//! - Every pointer passed to a hook is a context-owned cell; 0 is the invalid cell id.
//! - `box_*` returns an owned cell (one reference); `retain`/`release` transfer that count.
//! - The table is versioned so the bridge can reject an incompatible runtime before use.

/// Version of the runtime hook table layout.
pub const RUNTIME_HOOKS_VERSION: u32 = 1;

/// Reserved invalid cell id.
pub const INVALID_CELL: u64 = 0;

/// Boxes a PHP null value into an owned cell.
pub type BoxNullFn = unsafe extern "C" fn() -> u64;

/// Boxes a PHP bool (0 or 1) into an owned cell.
pub type BoxBoolFn = unsafe extern "C" fn(i64) -> u64;

/// Boxes a PHP int into an owned cell.
pub type BoxIntFn = unsafe extern "C" fn(i64) -> u64;

/// Boxes a PHP float into an owned cell.
pub type BoxFloatFn = unsafe extern "C" fn(f64) -> u64;

/// Copies a byte string into an owned PHP string cell.
pub type BoxStringFn = unsafe extern "C" fn(*const u8, u64) -> u64;

/// Unboxes a cell into the public tag and two payload words.
pub type UnboxFn = unsafe extern "C" fn(u64, *mut u32, *mut u64, *mut u64) -> i32;

/// Borrows a string cell's bytes and length.
pub type StringViewFn = unsafe extern "C" fn(u64, *mut *const u8, *mut u64) -> i32;

/// Adds one reference to a cell.
pub type RetainFn = unsafe extern "C" fn(u64) -> i32;

/// Releases one reference from a cell.
pub type ReleaseFn = unsafe extern "C" fn(u64) -> i32;

/// The runtime operations the host ABI bridge calls.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct RuntimeHooks {
    /// Must equal [`RUNTIME_HOOKS_VERSION`].
    pub abi_version: u32,
    /// Reserved, must be zero.
    pub reserved: u32,
    /// Boxes PHP null.
    pub box_null: BoxNullFn,
    /// Boxes a PHP bool.
    pub box_bool: BoxBoolFn,
    /// Boxes a PHP int.
    pub box_int: BoxIntFn,
    /// Boxes a PHP float.
    pub box_float: BoxFloatFn,
    /// Boxes a byte string.
    pub box_string: BoxStringFn,
    /// Unboxes a cell into tag and payload words.
    pub unbox: UnboxFn,
    /// Borrows a string cell's bytes.
    pub string_view: StringViewFn,
    /// Adds one cell reference.
    pub retain: RetainFn,
    /// Releases one cell reference.
    pub release: ReleaseFn,
}
