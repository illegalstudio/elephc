//! Purpose:
//! Tells the runtime whether this program can read the frames of an exception's trace.
//!
//! Called from:
//! - `crate::codegen::generate()` while it finishes the program's data.
//!
//! Key details:
//! - The runtime object is shared between programs, so the answer travels in a data word. Zero
//!   means that no exception keeps its frames as arrays.

use crate::ir::Module;

/// Emits `_throwable_frames_wanted`.
pub(in crate::codegen) fn emit_throwable_frames_flag(module: &Module) -> String {
    let wanted = u8::from(module.reads_throwable_frames());
    format!(".data\n.p2align 3\n.globl _throwable_frames_wanted\n_throwable_frames_wanted:\n    .quad {wanted}\n")
}
