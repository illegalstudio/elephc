//! Purpose:
//! Connects the stream decoder runtime to Memoir's owned output buffer helpers.
//!
//! Called from:
//! - `crate::codegen_support::runtime::io` during runtime emission.
//!
//! Key details:
//! - Memoir owns allocation, growth, copying, release, and the string heap kind.

use crate::codegen_support::emit::Emitter;

/// Emits the stream decoder's owned output buffer helpers.
pub fn emit_stream_decode_buffer(emitter: &mut Emitter) {
    elephc_memoir::buffers::stream_decode_buffer::emit_stream_decode_buffer(emitter);
}
