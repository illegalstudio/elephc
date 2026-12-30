//! Purpose: expose the Memoir string-array emitter.
//! Called from: compiler runtime orchestration.
//! Key details: Memoir owns slot layout and lifetime operations.

pub use elephc_memoir::values::shuffle_str::emit_shuffle_str;
