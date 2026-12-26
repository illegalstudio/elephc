//! Purpose:
//! Defines the acceptance selector stored in typed-property reference cells.
//!
//! Called from:
//! - Compiler EIR metadata for property-reference promotion.
//! - Memoir-backed runtime guards for writes through those cells.
//!
//! Key details:
//! - Numeric identities are packed into EIR and persisted in managed cell metadata.
//! - Mapping PHP types onto these storage selectors remains compiler semantics.

use core::fmt;

/// One physical typed-property acceptance selector stored in a reference cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct PropertyReferenceType(u8);

impl PropertyReferenceType {
    /// Weak integer assignment rules.
    pub const INT: Self = Self(1);
    /// Weak string assignment rules.
    pub const STRING: Self = Self(2);
    /// Weak floating-point assignment rules.
    pub const FLOAT: Self = Self(3);
    /// Weak boolean assignment rules.
    pub const BOOL: Self = Self(4);
    /// Literal false-only assignment rules.
    pub const FALSE: Self = Self(5);
    /// Array assignment rules.
    pub const ARRAY: Self = Self(6);

    /// Reconstructs a selector read from packed EIR metadata.
    pub const fn from_raw(raw: u8) -> Self { Self(raw) }

    /// Returns the compact selector stored in EIR and reference-cell metadata.
    pub const fn raw(self) -> u8 { self.0 }

    /// Returns the selector widened for emitted integer operands.
    pub const fn abi_i64(self) -> i64 { self.0 as i64 }
}

impl fmt::Display for PropertyReferenceType {
    /// Formats the ABI selector as a decimal assembly operand.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
}

#[cfg(feature = "codegen")]
/// Compares a target integer register with one property-reference selector.
pub fn emit_compare_property_reference_type(
    emitter: &mut impl crate::Emitter,
    register: &str,
    ty: PropertyReferenceType,
) {
    match emitter.arch() {
        crate::Arch::AArch64 => emitter.instruction(&format!("cmp {register}, #{ty}")),
        crate::Arch::X86_64 => emitter.instruction(&format!("cmp {register}, {ty}")),
    }
}

#[cfg(test)]
mod tests {
    use super::PropertyReferenceType;

    /// Keeps packed EIR and managed-cell selector identities stable.
    #[test]
    fn property_reference_types_keep_their_abi_identities() {
        assert_eq!(PropertyReferenceType::INT.raw(), 1);
        assert_eq!(PropertyReferenceType::FALSE.raw(), 5);
        assert_eq!(PropertyReferenceType::ARRAY.raw(), 6);
    }
}
