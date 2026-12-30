//! Purpose:
//! Defines the physical eval-scope flag word shared by compiler emission and Magician.
//!
//! Called from:
//! - Memoir's materialized eval-scope storage emitters.
//! - The compiler and Magician sides of the eval C ABI.
//!
//! Key details:
//! - Numeric identities are ABI-visible and independent of either consumer's semantics.
//! - Consumers combine typed flags and widen them only at their ABI boundary.

use core::fmt;
use core::ops::BitOr;

/// Physical flags stored in one eval-scope entry and exchanged through the eval C ABI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(transparent)]
pub struct EvalScopeFlags(u32);

impl EvalScopeFlags {
    /// No state is associated with this entry.
    pub const EMPTY: Self = Self(0);
    /// The entry exposes a visible value.
    pub const PRESENT: Self = Self(1 << 0);
    /// The entry was explicitly unset.
    pub const UNSET: Self = Self(1 << 1);
    /// Native code must resynchronize the entry.
    pub const DIRTY: Self = Self(1 << 2);
    /// The entry is a by-reference alias.
    pub const BY_REF: Self = Self(1 << 3);
    /// The scope owns the runtime cell handle.
    pub const OWNED: Self = Self(1 << 4);
    /// The incoming value is a synchronized native snapshot.
    pub const NATIVE_SNAPSHOT: Self = Self(1 << 5);
    /// A native name was detached by unset.
    pub const NATIVE_DETACHED: Self = Self(1 << 6);
    /// Retires a synchronized native snapshot after the compiled frame has reloaded it.
    pub const NATIVE_RETIRED: Self = Self(1 << 7);

    /// Returns the flag word at the Rust/C ABI boundary.
    #[inline]
    pub const fn abi_u32(self) -> u32 { self.0 }

    /// Returns the flag word widened for emitted integer operands.
    #[inline]
    pub const fn abi_i64(self) -> i64 { self.0 as i64 }

    /// Returns whether every selected flag is present in this word.
    #[inline]
    pub const fn contains(self, selected: Self) -> bool { self.0 & selected.0 == selected.0 }

    /// Clears the selected flags while preserving the other ABI bits.
    #[inline]
    pub const fn without(self, selected: Self) -> Self { Self(self.0 & !selected.0) }
}

impl BitOr for EvalScopeFlags {
    type Output = Self;

    /// Combines independent physical entry flags.
    #[inline]
    fn bitor(self, rhs: Self) -> Self::Output { Self(self.0 | rhs.0) }
}

impl fmt::Display for EvalScopeFlags {
    /// Formats the ABI word as a decimal assembly operand.
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Display::fmt(&self.0, f) }
}

#[cfg(test)]
mod tests {
    use super::EvalScopeFlags;

    /// Keeps the eval-scope ABI identities and typed combination stable.
    #[test]
    fn eval_scope_flags_keep_their_abi_identities() {
        assert_eq!(EvalScopeFlags::PRESENT.abi_u32(), 1);
        assert_eq!(EvalScopeFlags::OWNED.abi_u32(), 16);
        assert_eq!(EvalScopeFlags::NATIVE_DETACHED.abi_u32(), 64);
        assert_eq!(EvalScopeFlags::NATIVE_RETIRED.abi_u32(), 128);
        assert_eq!((EvalScopeFlags::PRESENT | EvalScopeFlags::DIRTY).abi_u32(), 5);
    }
}
