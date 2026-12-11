//! Purpose:
//! Registers eval string literals in the shared native INI origin registry.
//!
//! Called from:
//! - The eval runtime emitter and Magician's literal-value constructor.
//!
//! Key details:
//! - Only the owned native payload is registered; temporary Rust source addresses are never retained.
//! - Interning affects logical identity while ordinary Mixed ownership still releases native storage.

use super::*;

/// Boxes literal bytes through the ordinary constructor, then marks the owned payload before publication.
pub(crate) fn emit(emitter: &mut Emitter) {
    label_c_global(emitter, "__elephc_eval_value_string_literal");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // preserve C linkage across native allocation and origin registration
        emitter.bl_c("__elephc_eval_value_string");
        elephc_memoir::layout::emit_load_mixed_pair(emitter, "x1", "x2", "x0");
        abi::emit_call_label(emitter, "__rt_mbstring_ini_literal");
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore C linkage with the original boxed result still in x0
    } else {
        emitter.instruction("push rbp");                                        // preserve C linkage and align calls before constructing the literal
        emitter.instruction("mov rbp, rsp");                                    // retain a stable frame for the owned cell result
        emitter.instruction("sub rsp, 16");                                     // reserve one boxed-result slot and call-alignment padding
        emitter.bl_c("__elephc_eval_value_string");
        emitter.instruction("mov QWORD PTR [rsp], rax");                        // preserve the owning Mixed cell while passing its payload to the origin hook
        elephc_memoir::layout::emit_load_mixed_pair(emitter, "rax", "rdx", "rax");
        abi::emit_call_label(emitter, "__rt_mbstring_ini_literal");
        emitter.instruction("mov rax, QWORD PTR [rsp]");                        // return the owned cell after publishing its interned origin
        emitter.instruction("leave");                                           // restore C linkage and release the boxed-result slot
    }
    emitter.instruction("ret");                                                 // publish a complete literal whose future copies preserve logical identity
}
