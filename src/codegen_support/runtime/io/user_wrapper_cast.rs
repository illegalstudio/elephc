//! Purpose:
//! Exposes Memoir's stream-cast emitter through the compiler's runtime I/O module.
//!
//! Called from:
//! - Runtime emission for `stream_select` descriptor lookup.
//!
//! Key details:
//! - Memoir resolves the wrapper receiver and consumes the typed callback result.

pub use elephc_memoir::buffers::wrapper_results::emit_user_wrapper_stream_cast;
