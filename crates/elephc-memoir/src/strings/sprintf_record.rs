//! Purpose:
//! Defines the physical tag domain stored in native sprintf argument records.
//!
//! Called from:
//! - Compiler argument packing and the shared native sprintf conversion runtime.
//!
//! Key details:
//! - Ordinary records reuse canonical PHP value-tag identities.
//! - The erased-iterable marker is a formatter storage protocol, not a reference-cell tag.

use core::fmt;

use crate::{Arch, ValueTag};

/// One physical category stored beside a native sprintf argument payload.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct SprintfRecordTag(u8);

impl SprintfRecordTag {
    /// Type-erased iterable payload that must be classified by its managed heap kind.
    pub const ERASED_ITERABLE: Self = Self(11);

    /// Every record category whose PHP conversion is deferred until the format is parsed.
    pub const DEFERRED: [Self; 7] = [
        Self::from_value_tag(ValueTag::INDEXED_ARRAY),
        Self::from_value_tag(ValueTag::ASSOC_ARRAY),
        Self::from_value_tag(ValueTag::OBJECT),
        Self::from_value_tag(ValueTag::MIXED),
        Self::from_value_tag(ValueTag::RESOURCE),
        Self::from_value_tag(ValueTag::CALLABLE),
        Self::ERASED_ITERABLE,
    ];

    /// Builds an ordinary formatter record from a canonical runtime value tag.
    pub const fn from_value_tag(tag: ValueTag) -> Self { Self(tag.raw()) }

    /// Returns the physical byte identity stored in the formatter record.
    pub const fn raw(self) -> u8 { self.0 }
}

impl From<ValueTag> for SprintfRecordTag {
    /// Converts an ordinary runtime value tag into the matching formatter category.
    fn from(tag: ValueTag) -> Self { Self::from_value_tag(tag) }
}

impl fmt::Display for SprintfRecordTag {
    /// Keeps emitted decimal record operands identical to the native ABI.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
}

/// Loads one formatter-record category into a target integer register.
pub fn emit_load(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    tag: SprintfRecordTag,
) {
    emitter.emit_load_int_immediate(destination, i64::from(tag.raw()));
}

/// Compares a target integer register with one formatter-record category.
pub fn emit_compare(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
    register: &str,
    tag: SprintfRecordTag,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cmp {register}, #{tag}"));           // compare the physical formatter category
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp {register}, {tag}"));            // compare the physical formatter category
        }
    }
}

#[cfg(test)]
mod tests {
    use super::SprintfRecordTag;
    use crate::ValueTag;

    /// Formatter-only identities remain distinct from canonical PHP value tags at the type level.
    #[test]
    fn sprintf_record_tags_keep_their_abi_identities() {
        assert_eq!(SprintfRecordTag::from_value_tag(ValueTag::MIXED).raw(), 7);
        assert_eq!(SprintfRecordTag::ERASED_ITERABLE.raw(), 11);
        assert_eq!(SprintfRecordTag::DEFERRED.len(), 7);
    }
}
