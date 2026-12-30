//! The active null representation for a compilation (tagged vs sentinel).
//! Extracted from the root crate's `codegen_support::sentinels` (split step 7).

use std::cell::Cell;

/// collides with the real integer `9223372036854775806`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NullRepr {
    /// In-band `PHP_INT_MAX - 1` sentinel in one-word scalar slots (legacy opt-out).
    Sentinel,
    /// Inline two-word `{payload, tag}` scalars for null-capable slots (default).
    #[default]
    Tagged,
}

/// In-band null marker for unboxed scalar slots: `0x7fff_ffff_ffff_fffe` (= `PHP_INT_MAX - 1`).
pub const NULL_SENTINEL: i64 = 0x7fff_ffff_ffff_fffe;

thread_local! {
    /// Active null representation for the compilation running on this thread. One compilation
    /// is single-threaded, so a thread-local avoids threading the flag through every emitter
    /// signature; `generate`/`generate_user_asm` set it unconditionally at entry.
    static NULL_REPR: Cell<NullRepr> = const { Cell::new(NullRepr::Tagged) };
}

/// Installs the null representation for the compilation running on this thread. Must run
/// before type checking: parameter specialization consults it for null-capable widening.
pub fn set_null_repr(repr: NullRepr) {
    NULL_REPR.with(|cell| cell.set(repr));
}

/// Returns true when the active compilation uses the tagged null representation.
pub fn null_repr_is_tagged() -> bool {
    NULL_REPR.with(|cell| cell.get()) == NullRepr::Tagged
}

