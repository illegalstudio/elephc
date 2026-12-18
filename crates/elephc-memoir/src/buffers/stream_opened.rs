//! Purpose:
//! Defines the physical marker used to transfer an open stream descriptor through a string pair.
//!
//! Called from:
//! - Stream wrapper readers that defer reading until filters and cast policy are known.
//!
//! Key details:
//! - The marker pointer identifies the transfer; the length register holds `fd + 1`, so fd zero
//!   remains distinct from an open marker with no descriptor.

use crate::{Arch, Emitter};

/// The pointer-identity symbol for an opened stream result.
pub const MARKER: &str = "_stream_opened";
/// Stable storage bytes for the pointer-identity marker.
const MARKER_TEXT: &str = "opened";

/// Emits the marker's static storage after the compiler's stream diagnostics.
pub fn emit_marker_data(out: &mut String) {
    out.push_str(&format!(".globl {MARKER}\n{MARKER}:\n    .ascii \"{MARKER_TEXT}\"\n"));
}

/// Loads the opened-stream marker address into a target integer register.
pub fn emit_marker_address(emitter: &mut impl Emitter, destination: &str) {
    emitter.emit_symbol_address(destination, MARKER);
}

/// Encodes an open descriptor as the marker's nonzero length word.
pub fn emit_encode_fd(emitter: &mut impl Emitter, descriptor: &str, length: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("add {length}, {descriptor}, #1")), // preserve fd zero as a live descriptor
        Arch::X86_64 => emitter.instruction(&format!("lea {length}, [{descriptor} + 1]")), // preserve fd zero as a live descriptor
    }
}

/// Decodes the marker's nonzero length word into its owned descriptor.
pub fn emit_decode_fd(emitter: &mut impl Emitter, length: &str, descriptor: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("sub {descriptor}, {length}, #1")), // recover the transferred descriptor
        Arch::X86_64 => emitter.instruction(&format!("lea {descriptor}, [{length} - 1]")), // recover the transferred descriptor
    }
}
