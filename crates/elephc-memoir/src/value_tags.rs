//! Purpose:
//! Defines the canonical runtime value-tag identities shared by codegen and eval.
//!
//! Called from:
//! - Compiler boxing, container metadata and runtime helper emission.
//! - Magician value decoding and PHP type checks.
//!
//! Key details:
//! - The numeric identities are part of the native boxed-value ABI.
//! - PHP type selection remains in each consumer; this module owns only physical identities.

use core::fmt;

/// A boxed/container runtime value tag selected by compiler or eval semantics.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct ValueTag(u8);

impl ValueTag {
    /// Integer scalar payload.
    pub const INT: Self = Self(0);
    /// Persistent string pointer and byte-count payload.
    pub const STRING: Self = Self(1);
    /// IEEE-754 floating-point payload bits.
    pub const FLOAT: Self = Self(2);
    /// Boolean scalar payload.
    pub const BOOL: Self = Self(3);
    /// Packed indexed-array owner.
    pub const INDEXED_ARRAY: Self = Self(4);
    /// Associative hash-array owner.
    pub const ASSOC_ARRAY: Self = Self(5);
    /// Object owner.
    pub const OBJECT: Self = Self(6);
    /// Nested boxed Mixed owner or dynamic representation marker.
    pub const MIXED: Self = Self(7);
    /// PHP null payload.
    pub const NULL: Self = Self(8);
    /// Runtime resource owner.
    pub const RESOURCE: Self = Self(9);
    /// Native callable descriptor owner.
    pub const CALLABLE: Self = Self(10);
    /// Managed reference-cell owner stored by dynamic containers.
    pub const REFERENCE_CELL: Self = Self(11);

    /// Wraps a validated ABI tag supplied by an interoperability boundary.
    pub const fn new(tag: u8) -> Self { Self(tag) }

    /// Returns the runtime ABI tag for an authoritative target encoding.
    pub const fn raw(self) -> u8 { self.0 }
}

impl fmt::Display for ValueTag {
    /// Keeps emitted decimal tag operands identical to the existing assembly.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
}

#[cfg(feature = "codegen")]
/// Loads one canonical value tag into a target integer register.
pub fn emit_load_value_tag(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    tag: ValueTag,
) {
    emitter.emit_load_int_immediate(destination, i64::from(tag.raw()));
}

#[cfg(feature = "codegen")]
/// Compares a target integer register with one canonical value tag.
pub fn emit_compare_value_tag(
    emitter: &mut impl crate::Emitter,
    register: &str,
    tag: ValueTag,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("cmp {register}, #{tag}"));           // compare the runtime identity with the canonical tag
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("cmp {register}, {tag}"));            // compare the runtime identity with the canonical tag
        }
    }
}

#[cfg(test)]
mod tests {
    use super::ValueTag;

    /// Canonical value tags preserve the native ABI shared with generated programs.
    #[test]
    fn canonical_runtime_value_tags_keep_their_abi_identities() {
        assert_eq!(ValueTag::INT.raw(), 0);
        assert_eq!(ValueTag::STRING.raw(), 1);
        assert_eq!(ValueTag::FLOAT.raw(), 2);
        assert_eq!(ValueTag::BOOL.raw(), 3);
        assert_eq!(ValueTag::INDEXED_ARRAY.raw(), 4);
        assert_eq!(ValueTag::ASSOC_ARRAY.raw(), 5);
        assert_eq!(ValueTag::OBJECT.raw(), 6);
        assert_eq!(ValueTag::MIXED.raw(), 7);
        assert_eq!(ValueTag::NULL.raw(), 8);
        assert_eq!(ValueTag::RESOURCE.raw(), 9);
        assert_eq!(ValueTag::CALLABLE.raw(), 10);
        assert_eq!(ValueTag::REFERENCE_CELL.raw(), 11);
    }
}
