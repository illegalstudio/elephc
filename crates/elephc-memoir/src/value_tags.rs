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

    /// Returns the runtime ABI tag widened for Magician's unsigned cell protocol.
    pub const fn abi_u64(self) -> u64 { self.0 as u64 }

    /// Returns the runtime ABI tag widened for signed native call descriptors.
    pub const fn abi_i64(self) -> i64 { self.0 as i64 }
}

impl fmt::Display for ValueTag {
    /// Keeps emitted decimal tag operands identical to the existing assembly.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
}

/// An inclusive sequence of canonical runtime value tags.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ValueTagRange {
    first: ValueTag,
    last: ValueTag,
}

impl ValueTagRange {
    /// Builds an inclusive tag range whose ordering is part of the runtime ABI.
    pub const fn inclusive(first: ValueTag, last: ValueTag) -> Self {
        assert!(first.raw() <= last.raw());
        Self { first, last }
    }

    /// Returns the first tag accepted by the range.
    pub const fn first(self) -> ValueTag { self.first }

    /// Returns the last tag accepted by the range.
    pub const fn last(self) -> ValueTag { self.last }

    /// Returns the inclusive range width after normalization against its first tag.
    pub const fn normalized_max(self) -> u8 { self.last.raw() - self.first.raw() }

    /// Returns whether one canonical tag belongs to this inclusive ABI range.
    pub const fn contains(self, tag: ValueTag) -> bool {
        tag.raw() >= self.first.raw() && tag.raw() <= self.last.raw()
    }
}

/// Scalar tags accepted by weak scalar conversion paths.
pub const SCALAR_VALUE_TAGS: ValueTagRange =
    ValueTagRange::inclusive(ValueTag::INT, ValueTag::BOOL);

/// The two PHP array representations that compare by logical contents.
pub const ARRAY_VALUE_TAGS: ValueTagRange =
    ValueTagRange::inclusive(ValueTag::INDEXED_ARRAY, ValueTag::ASSOC_ARRAY);

/// Runtime values whose low payload word owns managed heap storage.
pub const REFCOUNTED_VALUE_TAGS: ValueTagRange =
    ValueTagRange::inclusive(ValueTag::INDEXED_ARRAY, ValueTag::MIXED);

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
/// Stores one canonical value tag at a target address without exposing its numeric identity.
///
/// Clobbers one target ABI scratch register. Callers with live scratch values must use
/// [`emit_store_value_tag_with_scratch`] and name a dead register explicitly.
pub fn emit_store_value_tag(
    emitter: &mut impl crate::TargetAbi,
    base: &str,
    offset: usize,
    tag: ValueTag,
) {
    let scratch = [
        emitter.secondary_scratch_reg(),
        emitter.symbol_scratch_reg(),
        emitter.tertiary_scratch_reg(),
    ]
    .into_iter()
    .find(|register| *register != base)
    .expect("the target ABI must expose a value-tag scratch register");
    emit_store_value_tag_with_scratch(emitter, base, offset, scratch, tag);
}

#[cfg(feature = "codegen")]
/// Stores one canonical value tag through a caller-selected dead scratch register.
pub fn emit_store_value_tag_with_scratch(
    emitter: &mut impl crate::TargetAbi,
    base: &str,
    offset: usize,
    scratch: &str,
    tag: ValueTag,
) {
    assert_ne!(base, scratch, "the value-tag scratch register must not alias the address base");
    emit_load_value_tag(emitter, scratch, tag);
    emitter.emit_store_to_address(scratch, base, offset);
}

#[cfg(feature = "codegen")]
/// Extracts a seven-bit canonical value tag from a packed native metadata word.
pub fn emit_extract_value_tag_from_metadata(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
    destination: &str,
    metadata: &str,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("ubfx {destination}, {metadata}, #8, #7")); // discard the kind byte and adjacent ownership flags
        }
        crate::Arch::X86_64 => {
            if destination != metadata {
                emitter.instruction(&format!("mov {destination}, {metadata}")); // preserve the complete metadata word for its caller
            }
            emitter.instruction(&format!("shr {destination}, 8"));             // position the packed value tag in the low byte
            emitter.instruction(&format!("and {destination}, 0x7f"));          // discard ownership and collector flags
        }
    }
}

#[cfg(feature = "codegen")]
/// Compares a target integer register with one canonical value tag.
pub fn emit_compare_value_tag(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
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

#[cfg(feature = "codegen")]
/// Selects one of two canonical value tags while preserving the caller's comparison flags.
pub fn emit_select_value_tag(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
    destination: &str,
    scratch: &str,
    when_true: ValueTag,
    when_false: ValueTag,
    aarch64_condition: &str,
    x86_64_condition: &str,
) {
    emit_load_value_tag(emitter, destination, when_false);
    emit_load_value_tag(emitter, scratch, when_true);
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!(
                "csel {destination}, {scratch}, {destination}, {aarch64_condition}"
            )); // select the canonical tag without reconstructing its numeric identity
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!(
                "cmov{x86_64_condition} {destination}, {scratch}"
            )); // select the canonical tag without reconstructing its numeric identity
        }
    }
}

#[cfg(feature = "codegen")]
/// Normalizes a runtime tag against an inclusive range and compares it with that range's width.
///
/// The caller can use an unsigned condition to test whether the source tag belongs to the range.
pub fn emit_compare_value_tag_range(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
    destination: &str,
    source: &str,
    range: ValueTagRange,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("sub {destination}, {source}, #{}", range.first())); // normalize the candidate against the first canonical tag
            emitter.instruction(&format!("cmp {destination}, #{}", range.normalized_max())); // accept only the inclusive canonical range
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("lea {destination}, [{source} - {}]", range.first())); // normalize the candidate against the first canonical tag
            emitter.instruction(&format!("cmp {destination}, {}", range.normalized_max())); // accept only the inclusive canonical range
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ARRAY_VALUE_TAGS, REFCOUNTED_VALUE_TAGS, SCALAR_VALUE_TAGS, ValueTag};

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
        assert_eq!(ValueTag::REFERENCE_CELL.abi_u64(), 11);
        assert_eq!(ValueTag::REFERENCE_CELL.abi_i64(), 11);
    }

    /// Canonical ranges retain the physical ordering used by branchless runtime classification.
    #[test]
    fn canonical_runtime_value_tag_ranges_keep_their_abi_geometry() {
        assert_eq!(SCALAR_VALUE_TAGS.first(), ValueTag::INT);
        assert_eq!(SCALAR_VALUE_TAGS.last(), ValueTag::BOOL);
        assert_eq!(SCALAR_VALUE_TAGS.normalized_max(), 3);
        assert_eq!(ARRAY_VALUE_TAGS.first(), ValueTag::INDEXED_ARRAY);
        assert_eq!(ARRAY_VALUE_TAGS.last(), ValueTag::ASSOC_ARRAY);
        assert_eq!(ARRAY_VALUE_TAGS.normalized_max(), 1);
        assert_eq!(REFCOUNTED_VALUE_TAGS.first(), ValueTag::INDEXED_ARRAY);
        assert_eq!(REFCOUNTED_VALUE_TAGS.last(), ValueTag::MIXED);
        assert_eq!(REFCOUNTED_VALUE_TAGS.normalized_max(), 3);
        assert!(SCALAR_VALUE_TAGS.contains(ValueTag::STRING));
        assert!(!SCALAR_VALUE_TAGS.contains(ValueTag::OBJECT));
    }
}
