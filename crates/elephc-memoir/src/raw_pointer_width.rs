//! Purpose:
//! Defines the physical widths shared by emitted and host-executed raw-pointer access.
//!
//! Called from:
//! - Memoir's codegen raw-pointer emitters.
//! - Memoir's Magician runtime raw-pointer operations.
//!
//! Key details:
//! - Width selection is physical memory policy and stays independent of PHP semantics.

/// Integer widths supported by the raw-pointer builtin family.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawIntegerWidth {
    /// One unsigned byte.
    Byte,
    /// One native-endian unsigned 16-bit word.
    Half,
    /// One native-endian unsigned 32-bit word.
    Word32,
    /// One native-endian signed 64-bit word.
    Word64,
}

/// IEEE 754 widths supported by raw-pointer floating-point access.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RawFloatWidth {
    /// One IEEE 754 single-precision value.
    Single,
    /// One IEEE 754 double-precision value.
    Double,
}
