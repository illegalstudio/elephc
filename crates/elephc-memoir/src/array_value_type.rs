//! Purpose:
//! Defines the physical element-layout identities stored in indexed-array and hash headers.
//!
//! Called from:
//! - Memoir array allocation, conversion, cloning and packed-slot helpers.
//! - Compiler type-to-storage mapping at array and hash construction boundaries.
//!
//! Key details:
//! - Ordinary layouts reuse a canonical [`ValueTag`] identity.
//! - Tagged-scalar and pointer-word layouts are storage protocols, not PHP value tags.

use core::fmt;

use crate::ValueTag;

/// A physical element-layout identity stored in container metadata.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct ArrayValueType(u8);

impl ArrayValueType {
    /// Inline scalar payload whose neighboring word carries its dynamic [`ValueTag`].
    pub const TAGGED_SCALAR: Self = Self(11);
    /// Raw nullable pointer word, normalized to integer or null when boxed.
    pub const POINTER_WORD: Self = Self(13);

    /// Builds an ordinary array layout from the canonical tag of every stored value.
    pub const fn from_value_tag(tag: ValueTag) -> Self { Self(tag.raw()) }

    /// Wraps a validated container-layout identity loaded from an interoperability boundary.
    pub const fn new(raw: u8) -> Self { Self(raw) }

    /// Returns the physical metadata byte written to a container header.
    pub const fn raw(self) -> u8 { self.0 }
}

impl From<ValueTag> for ArrayValueType {
    /// Converts an ordinary runtime value tag into the matching container layout.
    fn from(tag: ValueTag) -> Self { Self::from_value_tag(tag) }
}

impl fmt::Display for ArrayValueType {
    /// Keeps emitted decimal metadata operands identical to the native ABI.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
}

#[cfg(feature = "codegen")]
/// Loads one physical container-layout identity into a target integer register.
pub fn emit_load_array_value_type(
    emitter: &mut impl crate::TargetAbi,
    destination: &str,
    value_type: impl Into<ArrayValueType>,
) {
    let value_type = value_type.into();
    emitter.emit_load_int_immediate(destination, i64::from(value_type.raw()));
}

#[cfg(feature = "codegen")]
/// Stores one physical container layout at an address without exposing its numeric identity.
pub fn emit_store_array_value_type(
    emitter: &mut impl crate::TargetAbi,
    base: &str,
    offset: usize,
    value_type: impl Into<ArrayValueType>,
) {
    let scratch = [
        emitter.secondary_scratch_reg(),
        emitter.symbol_scratch_reg(),
        emitter.tertiary_scratch_reg(),
    ]
    .into_iter()
    .find(|register| *register != base)
    .expect("the target ABI must expose a container-layout scratch register");
    emit_load_array_value_type(emitter, scratch, value_type);
    emitter.emit_store_to_address(scratch, base, offset);
}

#[cfg(feature = "codegen")]
/// Compares a target integer register with one physical container-layout identity.
pub fn emit_compare_array_value_type(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
    register: &str,
    value_type: impl Into<ArrayValueType>,
) {
    let value_type = value_type.into();
    match emitter.arch() {
        crate::Arch::AArch64 => {
            emitter.instruction(&format!("cmp {register}, #{value_type}"));    // compare the container metadata with its canonical layout identity
        }
        crate::Arch::X86_64 => {
            emitter.instruction(&format!("cmp {register}, {value_type}"));     // compare the container metadata with its canonical layout identity
        }
    }
}

#[cfg(feature = "codegen")]
/// Compares container metadata with an inclusive sequence of ordinary value layouts.
pub fn emit_compare_array_value_type_range(
    emitter: &mut (impl crate::AssemblyEmitter + crate::TargetAbi),
    scratch: &str,
    register: &str,
    range: crate::ValueTagRange,
) {
    crate::emit_compare_value_tag_range(emitter, scratch, register, range);
}

#[cfg(test)]
mod tests {
    use super::ArrayValueType;
    use crate::ValueTag;

    /// Container-only layouts stay distinct from canonical PHP value tags at the type level.
    #[test]
    fn special_array_value_types_keep_their_abi_identities() {
        assert_eq!(ArrayValueType::TAGGED_SCALAR.raw(), 11);
        assert_eq!(ArrayValueType::POINTER_WORD.raw(), 13);
        assert_eq!(ArrayValueType::from_value_tag(ValueTag::MIXED).raw(), 7);
    }
}
