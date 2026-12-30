//! Purpose:
//! Owns the native stack geometry used while walking and rendering PHP backtraces.
//!
//! Called from:
//! - EIR Core builtin lowering for `debug_backtrace()` and `debug_print_backtrace()`.
//! - Per-function frame-reader callbacks emitted by the compiler.
//!
//! Key details:
//! - The compiler chooses PHP-visible fields and rendering policy.
//! - Memoir owns walk state, callback scratch fields, linkage storage and alignment.

use crate::Arch;

const WORD_BYTES: usize = 8;

/// Storage contract for an active activation-chain walk.
pub struct TraceWalkStorage;

impl TraceWalkStorage {
    /// Bytes needed when materializing a backtrace array.
    pub const MATERIALIZE_BYTES: usize = 6 * WORD_BYTES;

    /// Bytes needed when printing a backtrace directly.
    pub const PRINT_BYTES: usize = 4 * WORD_BYTES;
}

/// Semantic fields in an activation-chain walk.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TraceWalkField {
    /// Current activation record.
    Cursor,
    /// Requested PHP frame limit.
    Limit,
    /// Number of visible frames already consumed.
    Count,
    /// PHP debug-backtrace option bits.
    Options,
    /// Owned result array used by materializing walks.
    Array,
}

impl TraceWalkField {
    /// Returns the Memoir-owned stack displacement for this field.
    pub const fn offset(self) -> usize {
        match self {
            Self::Cursor => 0,
            Self::Limit => WORD_BYTES,
            Self::Count => 2 * WORD_BYTES,
            Self::Options => 3 * WORD_BYTES,
            Self::Array => 4 * WORD_BYTES,
        }
    }

    /// Returns this field's displacement after an additional temporary stack reservation.
    pub const fn shifted(self, stack_bytes: usize) -> usize {
        self.offset() + stack_bytes
    }
}

/// Storage contract for one suspended-frame reader callback.
pub struct FrameReaderStorage;

impl FrameReaderStorage {
    /// Returns the callback scratch bytes reserved on the selected architecture.
    pub const fn bytes(arch: Arch) -> usize {
        match arch {
            Arch::AArch64 => 8 * WORD_BYTES,
            Arch::X86_64 => 6 * WORD_BYTES,
        }
    }

    /// Returns the AArch64 saved frame-linkage displacement.
    pub const fn aarch64_linkage_offset() -> usize {
        6 * WORD_BYTES
    }
}

/// Semantic fields in one suspended-frame reader callback.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum FrameReaderField {
    /// Source call-site line.
    Line,
    /// PHP debug-backtrace option bits.
    Options,
    /// Actual caller argument count.
    ArgumentCount,
    /// Materialize sentinel or zero-based print index.
    PrintIndex,
    /// Number of arguments already rendered.
    PrintedArgumentCount,
}

impl FrameReaderField {
    /// Returns the Memoir-owned stack displacement for this field.
    pub const fn offset(self) -> usize {
        match self {
            Self::Line => 0,
            Self::Options => WORD_BYTES,
            Self::ArgumentCount => 2 * WORD_BYTES,
            Self::PrintIndex => 3 * WORD_BYTES,
            Self::PrintedArgumentCount => 4 * WORD_BYTES,
        }
    }

    /// Returns this field's displacement after an additional temporary stack reservation.
    pub const fn shifted(self, stack_bytes: usize) -> usize {
        self.offset() + stack_bytes
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Backtrace walk and reader fields fit every reserved native frame.
    #[test]
    fn backtrace_storage_geometry_is_self_consistent() {
        assert!(TraceWalkField::Array.offset() + WORD_BYTES <= TraceWalkStorage::MATERIALIZE_BYTES);
        assert!(TraceWalkField::Options.offset() + WORD_BYTES <= TraceWalkStorage::PRINT_BYTES);
        assert!(FrameReaderField::PrintedArgumentCount.offset() + WORD_BYTES <= FrameReaderStorage::bytes(Arch::X86_64));
        assert!(FrameReaderStorage::aarch64_linkage_offset() + 2 * WORD_BYTES <= FrameReaderStorage::bytes(Arch::AArch64));
    }
}
