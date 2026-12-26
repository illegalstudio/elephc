//! Purpose:
//! Owns the fixed storage geometry used by PCNTL signal and CPU-affinity adapters.
//!
//! Called from:
//! - Elephc PCNTL lowering for native stack frames and signal buffers.
//! - Magician PCNTL builtins for shared CPU-affinity bounds.
//!
//! Key details:
//! - PHP validation and syscall selection stay with each consumer.
//! - Memoir owns every byte count and field displacement in the native staging records.

use core::mem::size_of;

/// Maximum number of CPU identifiers accepted by the shared PCNTL affinity ABI.
pub const CPU_CAPACITY: usize = 1024;

/// Number of signal identifiers accepted by PCNTL mask and wait adapters.
pub const SIGNAL_CAPACITY: usize = 128;

/// Bytes reserved for one PCNTL diagnostic returned by a native bridge.
pub const WARNING_BUFFER_BYTES: usize = 256;

const WORD_BYTES: usize = size_of::<i64>();

/// Storage contract for the CPU-affinity result and its scalar metadata.
pub struct CpuAffinityFrame;

impl CpuAffinityFrame {
    /// Bytes reserved for CPU identifiers.
    pub const BUFFER_BYTES: usize = CPU_CAPACITY * WORD_BYTES;

    /// Complete aligned frame size.
    pub const BYTES: usize = Self::BUFFER_BYTES + 4 * WORD_BYTES;
}

/// Semantic fields in one CPU-affinity frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CpuAffinityField {
    /// First CPU identifier in the contiguous native buffer.
    Buffer,
    /// Number of valid identifiers returned by the bridge.
    Count,
    /// Process identifier supplied by PHP.
    ProcessId,
}

impl CpuAffinityField {
    /// Returns the Memoir-owned stack displacement for this field.
    pub const fn offset(self) -> usize {
        match self {
            Self::Buffer => 0,
            Self::Count => CpuAffinityFrame::BUFFER_BYTES,
            Self::ProcessId => CpuAffinityFrame::BUFFER_BYTES + WORD_BYTES,
        }
    }
}

/// Storage contract for `pcntl_sigprocmask()` staging.
pub struct SignalMaskFrame;

impl SignalMaskFrame {
    /// Bytes reserved for normalized signal identifiers.
    pub const BUFFER_BYTES: usize = SIGNAL_CAPACITY * WORD_BYTES;

    /// Complete aligned frame size.
    pub const BYTES: usize = Self::BUFFER_BYTES + 6 * WORD_BYTES;
}

/// Semantic fields in one signal-mask frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignalMaskField {
    /// First normalized signal identifier.
    Buffer,
    /// Requested mask operation.
    Mode,
    /// Native result buffer pointer or returned count.
    Result,
    /// Pointer to the signal identifier array.
    Signals,
    /// Number of signal identifiers.
    Count,
    /// Optional normalized-array owner.
    Normalized,
}

impl SignalMaskField {
    /// Returns the Memoir-owned stack displacement for this field.
    pub const fn offset(self) -> usize {
        let tail = SignalMaskFrame::BUFFER_BYTES;
        match self {
            Self::Buffer => 0,
            Self::Mode => tail,
            Self::Result => tail + WORD_BYTES,
            Self::Signals => tail + 2 * WORD_BYTES,
            Self::Count => tail + 3 * WORD_BYTES,
            Self::Normalized => tail + 4 * WORD_BYTES,
        }
    }
}

/// Storage contract for synchronous signal-wait staging.
pub struct SignalWaitFrame;

impl SignalWaitFrame {
    /// Bytes reserved for the platform-neutral bridge `siginfo` payload.
    pub const SIGINFO_BYTES: usize = 96;

    /// Complete aligned frame size.
    pub const BYTES: usize = Self::SIGINFO_BYTES + 8 * WORD_BYTES;
}

/// Semantic fields in one signal-wait frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignalWaitField {
    /// Start of the bridge `siginfo` payload.
    Siginfo,
    /// Pointer to the signal identifier array.
    Signals,
    /// Number of signal identifiers.
    Count,
    /// Timeout seconds.
    Seconds,
    /// Timeout nanoseconds.
    Nanoseconds,
    /// Native wait result.
    Result,
    /// Optional normalized-array owner.
    Normalized,
}

impl SignalWaitField {
    /// Returns the Memoir-owned stack displacement for this field.
    pub const fn offset(self) -> usize {
        let tail = SignalWaitFrame::SIGINFO_BYTES;
        match self {
            Self::Siginfo => 0,
            Self::Signals => tail,
            Self::Count => tail + WORD_BYTES,
            Self::Seconds => tail + 2 * WORD_BYTES,
            Self::Nanoseconds => tail + 3 * WORD_BYTES,
            Self::Result => tail + 4 * WORD_BYTES,
            Self::Normalized => tail + 5 * WORD_BYTES,
        }
    }
}

/// Storage contract for one signal-array normalization walk.
pub struct SignalNormalizationFrame;

impl SignalNormalizationFrame {
    /// Complete aligned frame size.
    pub const BYTES: usize = 6 * WORD_BYTES;
}

/// Semantic fields in one signal-array normalization frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignalNormalizationField {
    /// Borrowed source array.
    Source,
    /// Owned normalized destination array.
    Destination,
    /// Current packed-array index.
    Index,
    /// Number of source values.
    Count,
    /// Associative-array traversal cursor.
    Cursor,
}

impl SignalNormalizationField {
    /// Returns the Memoir-owned stack displacement for this field.
    pub const fn offset(self) -> usize {
        match self {
            Self::Source => 0,
            Self::Destination => WORD_BYTES,
            Self::Index => 2 * WORD_BYTES,
            Self::Count => 3 * WORD_BYTES,
            Self::Cursor => 4 * WORD_BYTES,
        }
    }
}

/// Storage contract for weak string-to-signal coercion.
pub struct SignalStringCoercionFrame;

impl SignalStringCoercionFrame {
    /// Complete aligned frame size.
    pub const BYTES: usize = 4 * WORD_BYTES;
}

/// Semantic fields in one signal string-coercion frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SignalStringCoercionField {
    /// Original string pointer.
    Pointer,
    /// Original string byte length.
    Length,
    /// Converted integer result.
    Integer,
    /// Whether the complete string was numeric.
    FullyNumeric,
}

impl SignalStringCoercionField {
    /// Returns the Memoir-owned stack displacement for this field.
    pub const fn offset(self) -> usize {
        match self {
            Self::Pointer => 0,
            Self::Length => WORD_BYTES,
            Self::Integer => 2 * WORD_BYTES,
            Self::FullyNumeric => 3 * WORD_BYTES,
        }
    }
}

/// Storage contract for one `pcntl_exec()` array traversal.
pub struct ExecFrame;

impl ExecFrame {
    /// Complete aligned frame size, including one staged Mixed cell.
    pub const BYTES: usize = 10 * WORD_BYTES;
}

/// Semantic fields in one `pcntl_exec()` traversal frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExecField {
    /// Native argv or envp builder.
    Builder,
    /// Borrowed PHP source container.
    Container,
    /// Associative-array traversal cursor.
    Cursor,
    /// Packed-array traversal index.
    Index,
    /// Low word of the active associative key.
    KeyLow,
    /// High word of the active associative key.
    KeyHigh,
    /// Start of the staged Mixed cell used for scalar conversion.
    MixedCell,
}

impl ExecField {
    /// Returns the Memoir-owned stack displacement for this field.
    pub const fn offset(self) -> usize {
        match self {
            Self::Builder => 0,
            Self::Container => WORD_BYTES,
            Self::Cursor => 2 * WORD_BYTES,
            Self::Index => 3 * WORD_BYTES,
            Self::KeyLow => 4 * WORD_BYTES,
            Self::KeyHigh => 5 * WORD_BYTES,
            Self::MixedCell => 6 * WORD_BYTES,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every staging frame keeps its semantic tail inside the reserved storage.
    #[test]
    fn pcntl_frame_geometry_is_self_consistent() {
        assert!(CpuAffinityField::ProcessId.offset() + WORD_BYTES <= CpuAffinityFrame::BYTES);
        assert!(SignalMaskField::Normalized.offset() + WORD_BYTES <= SignalMaskFrame::BYTES);
        assert!(SignalWaitField::Normalized.offset() + WORD_BYTES <= SignalWaitFrame::BYTES);
        assert!(SignalNormalizationField::Cursor.offset() + WORD_BYTES <= SignalNormalizationFrame::BYTES);
        assert!(SignalStringCoercionField::FullyNumeric.offset() + WORD_BYTES <= SignalStringCoercionFrame::BYTES);
        assert!(ExecField::MixedCell.offset() + 3 * WORD_BYTES <= ExecFrame::BYTES);
    }
}
