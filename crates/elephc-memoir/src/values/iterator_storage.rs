//! Purpose:
//! Defines native iterator frame storage and owns its saved successor keys.
//!
//! Called from:
//! - EIR iterator lowering and the hash resync runtime.
//!
//! Key details:
//! - The caller selects frame placement and cursor resumption policy.
//! - Each populated string key carries one independent heap owner.

use crate::{Arch, Emitter};

const ITER_SOURCE_OFFSET_DELTA: usize = 0;
const ITER_CURSOR_OFFSET_DELTA: usize = 8;
const ITER_KEY_LO_OFFSET_DELTA: usize = 16;
const ITER_KEY_HI_OFFSET_DELTA: usize = 24;
const ITER_VALUE_LO_OFFSET_DELTA: usize = 32;
const ITER_VALUE_HI_OFFSET_DELTA: usize = 40;
const ITER_VALUE_TAG_OFFSET_DELTA: usize = 48;
const ITER_VALUE_ADDR_OFFSET_DELTA: usize = 56;
const ITER_SNAPSHOT_LEN_OFFSET_DELTA: usize = 64;
/// Table pointer the current associative cursor was computed against.
///
/// `IterNext` compares the live container published by the loop body against this word. A
/// mismatch means growth or a copy-on-write split replaced the table, so the source word is
/// republished before key-identity validation rebuilds the cursor from the successor anchors.
const ITER_TABLE_SNAPSHOT_OFFSET_DELTA: usize = 72;
/// Owned keys of the next two entries the cursor can yield, used after table relocation.
///
/// String keys carry one retain per occupied anchor word pair. The primary anchor is the immediate
/// successor. The fallback anchor is its successor, so deleting the immediate successor before a
/// grow still resumes at the first surviving entry. Integer anchors carry no heap ownership.
const ITER_NEXT_KEY_LO_OFFSET_DELTA: usize = 80;
const ITER_NEXT_KEY_HI_OFFSET_DELTA: usize = 88;
const ITER_FALLBACK_KEY_LO_OFFSET_DELTA: usize = 96;
const ITER_FALLBACK_KEY_HI_OFFSET_DELTA: usize = 104;
/// Key high word meaning "no successor entry to resume from".
///
/// A live key uses -1 for an integer key and a non-negative length for a string key, so this can
/// never collide with one. Shared by lowering and runtime resync.
pub const NO_SUCCESSOR_KEY_MARKER: i64 = -2;

/// Bytes required for a complete native iterator frame record.
pub const STATE_BYTES: usize = ITER_FALLBACK_KEY_HI_OFFSET_DELTA + 8;

/// Semantic fields stored in a native iterator frame.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum IteratorField {
    /// Current iterable container.
    Source,
    /// Current indexed position or hash entry pointer.
    Cursor,
    /// Low word of the current key.
    KeyLow,
    /// High word of the current key.
    KeyHigh,
    /// Low word of the current value.
    ValueLow,
    /// High word of the current value.
    ValueHigh,
    /// Runtime tag of the current value.
    ValueTag,
    /// Address of the current mutable value.
    ValueAddress,
    /// Indexed-container length captured at iterator start.
    SnapshotLength,
    /// Hash-table pointer used to compute the current cursor.
    TableSnapshot,
    /// Low word of the primary successor key.
    NextKeyLow,
    /// High word of the primary successor key.
    NextKeyHigh,
    /// Low word of the fallback successor key.
    FallbackKeyLow,
    /// High word of the fallback successor key.
    FallbackKeyHigh,
}

impl IteratorField {
    /// Returns this field's stack offset inside the caller-selected iterator frame.
    pub const fn frame_offset(self, frame_base: usize) -> usize {
        frame_base - self.delta()
    }

    /// Returns the private distance from the iterator frame base.
    const fn delta(self) -> usize {
        match self {
            Self::Source => ITER_SOURCE_OFFSET_DELTA,
            Self::Cursor => ITER_CURSOR_OFFSET_DELTA,
            Self::KeyLow => ITER_KEY_LO_OFFSET_DELTA,
            Self::KeyHigh => ITER_KEY_HI_OFFSET_DELTA,
            Self::ValueLow => ITER_VALUE_LO_OFFSET_DELTA,
            Self::ValueHigh => ITER_VALUE_HI_OFFSET_DELTA,
            Self::ValueTag => ITER_VALUE_TAG_OFFSET_DELTA,
            Self::ValueAddress => ITER_VALUE_ADDR_OFFSET_DELTA,
            Self::SnapshotLength => ITER_SNAPSHOT_LEN_OFFSET_DELTA,
            Self::TableSnapshot => ITER_TABLE_SNAPSHOT_OFFSET_DELTA,
            Self::NextKeyLow => ITER_NEXT_KEY_LO_OFFSET_DELTA,
            Self::NextKeyHigh => ITER_NEXT_KEY_HI_OFFSET_DELTA,
            Self::FallbackKeyLow => ITER_FALLBACK_KEY_LO_OFFSET_DELTA,
            Self::FallbackKeyHigh => ITER_FALLBACK_KEY_HI_OFFSET_DELTA,
        }
    }
}

const KEYS: [(usize, usize); 2] = [
    (ITER_NEXT_KEY_LO_OFFSET_DELTA, ITER_NEXT_KEY_HI_OFFSET_DELTA),
    (ITER_FALLBACK_KEY_LO_OFFSET_DELTA, ITER_FALLBACK_KEY_HI_OFFSET_DELTA),
];

/// Initializes both key pairs with the no-successor marker.
pub fn emit_clear_successor_keys<E: Emitter>(
    emitter: &mut E, offset: usize, store: fn(&mut E, &str, usize, &str),
) {
    let value = emitter.secondary_scratch_reg();
    let scratch = emitter.tertiary_scratch_reg();
    for (low, high) in KEYS {
        emitter.emit_load_int_immediate(value, 0);
        store(emitter, value, offset - low, scratch);
        emitter.emit_load_int_immediate(value, NO_SUCCESSOR_KEY_MARKER);
        store(emitter, value, offset - high, scratch);
    }
}

/// Lifetime operation applied to all initialized iterator key owners.
#[derive(Clone, Copy)]
pub enum KeyOwnership {
    /// Acquire each key for the destination.
    Retain,
    /// Retire each key as the iterator exits.
    Release,
}

/// Calls a native retain or retirement routine for each populated string-key owner.
pub fn emit_change_key_owners(
    emitter: &mut impl Emitter, offset: usize, done: &[String; 2], operation: KeyOwnership,
) {
    for ((low, high), done) in KEYS.into_iter().zip(done) {
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.load_at_offset("x9", offset - high);
                emitter.instruction("cmp x9, #0");                              // identify string keys by a non-negative length
                emitter.instruction(&format!("b.lt {done}"));                   // integer and absent markers own no string
                emitter.load_at_offset("x0", offset - low);
                emitter.instruction(&format!("cbz x0, {done}"));                // skip a cleared pointer
            }
            Arch::X86_64 => {
                emitter.load_at_offset("r10", offset - high);
                emitter.instruction("cmp r10, 0");                              // identify string keys by a non-negative length
                emitter.instruction(&format!("jl {done}"));                     // integer and absent markers own no string
                emitter.load_at_offset("rax", offset - low);
                emitter.instruction("test rax, rax");                           // inspect the pointer before acquiring ownership
                emitter.instruction(&format!("jz {done}"));                     // skip a cleared pointer
            }
        }
        match operation {
            KeyOwnership::Retain => crate::reference_count::retain(emitter),
            KeyOwnership::Release => crate::reference_count::release(emitter),
        }
        emitter.label(done);
    }
}
