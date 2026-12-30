//! Purpose:
//! Connects the mbstring live-variable bridge to native memory operations in Memoir.
//!
//! Called from:
//! - Runtime assembly emission when mbstring is enabled.
//!
//! Key details:
//! - Memoir emits the accessors and owner updates through the compiler's target ABI.

use crate::codegen_support::emit::Emitter;

/// Emits the opaque C accessors for the mbstring live-variable bridge.
pub(super) fn emit(emitter: &mut Emitter) {
    elephc_memoir::interop::native_variable::emit_mbstring_accessors(emitter);
}
