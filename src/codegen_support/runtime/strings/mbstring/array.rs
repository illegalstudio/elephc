//! Purpose:
//! Copies packed bridge string arrays into native indexed arrays of owned Mixed cells.
//!
//! Called from:
//! - The shared mbstring status adapter for array results.
//!
//! Key details:
//! - Inputs are packed bytes, byte length, and element count in the target C argument registers.
//! - Every length is checked before reading; malformed framing releases partial ownership.
//! - The fresh array preserves ordinary COW metadata and owns each copied binary string.

use super::Emitter;
use elephc_memoir::values::packed_mixed_prefix;

/// Binds the mbstring wire-result symbol to Memoir's owned materializer.
pub(super) fn emit(emitter: &mut Emitter) {
    emitter.label_global("__rt_mbstring_string_array");
    packed_mixed_prefix::emit_from_length_prefixed_bytes(emitter, "__rt_mbstring_array");
}
