//! Purpose:
//! Protects public serialize calls and their reference registries across nested hooks.
//!
//! Called from:
//! - The serializer emitter and EIR serialize builtin lowering.
//!
//! Key details:
//! - Legacy callbacks share references; other calls start an identity map of their own, keep the
//!   enclosing one aside, and release theirs on the way out.
//! - A guarded dispatch restores state before propagating a callback exception.
//! - Each call owns a growable output stream (`_ser_stream`, see `stream.rs`) whose descriptor
//!   lives in this frame, so a `serialize()` inside a hook gets its own stream. The enclosing
//!   stream is reinstated on every exit, and a grown buffer is freed when a hook throws.
//! - `__elephc_session_root_unnumbered()` lets the `--web` session prelude number the values of a
//!   session as php-src does, where the array holding the entries takes no reference slot.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::runtime::exceptions::emit_guarded_cleanup_call;

const FRAME: usize = 144;
const PENDING: usize = 8;
const LEGACY: usize = 16;
const COUNTER: usize = 24;
const MAP: usize = 32;
const LENGTH: usize = 48;
const POINTER: usize = 56;
const HIGH: usize = 64;
const LOW: usize = 72;
const TAG: usize = 80;
const STREAM: usize = 120; // 32-byte `__rt_strbuf_*` descriptor owned by this call (spans 120 down to 89)
const OUTER: usize = 128; // the enclosing call's `_ser_stream`, reinstated on every exit

/// Emits `__elephc_session_root_unnumbered(encode, decode)`, a C-ABI entry that marks the root
/// array of the next `serialize()` (when `encode` is 1) or `unserialize()` (when `decode` is 1)
/// as taking no reference slot.
fn emit_session_numbering(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: session reference numbering ---");
    let symbol = emitter.target.extern_symbol("__elephc_session_root_unnumbered");
    emitter.label_global(&symbol);
    for (index, mark) in ["_ser_root_unnumbered", "_unser_root_unnumbered"].into_iter().enumerate() {
        let value = abi::int_arg_reg_name(emitter.target, index);
        abi::emit_store_reg_to_symbol(emitter, value, mark, 0);
    }
    abi::emit_return(emitter);
}

/// Emits an exception-safe public entry and its unary guarded dispatch adapter.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_session_numbering(emitter);
    let result = abi::int_result_reg(emitter);
    let scratch = abi::secondary_scratch_reg(emitter);
    // -- preserve public operands and select shared or isolated references --
    emitter.blank();
    emitter.label_global("__rt_serialize_call_value");
    abi::emit_frame_prologue(emitter, FRAME);
    for (index, offset) in [TAG, LOW, HIGH].into_iter().enumerate() {
        abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, index), offset);
    }
    abi::emit_store_zero_to_local_slot(emitter, PENDING);
    // -- open this call's output stream at the scratch tail and install it as the active one --
    let arg0 = abi::int_arg_reg_name(emitter.target, 0);
    abi::emit_load_symbol_to_reg(emitter, result, "_ser_stream", 0);
    abi::store_at_offset(emitter, result, OUTER);
    abi::emit_frame_slot_address(emitter, arg0, STREAM);
    abi::emit_call_label(emitter, "__rt_strbuf_init");
    abi::emit_frame_slot_address(emitter, result, STREAM);
    abi::emit_store_reg_to_symbol(emitter, result, "_ser_stream", 0);
    abi::emit_load_symbol_to_reg(emitter, result, "_ser_legacy_active", 0);
    abi::store_at_offset(emitter, result, LEGACY);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_serialize_context_ready");
    for (symbol, offset) in [("_ser_value_counter", COUNTER), ("_ser_obj_map", MAP)] {
        abi::emit_load_symbol_to_reg(emitter, result, symbol, 0);
        abi::store_at_offset(emitter, result, offset);
    }
    abi::emit_call_label(emitter, "__rt_serialize_begin");
    emitter.label("__rt_serialize_context_ready");
    // -- a root array left out of the numbering starts the counter one step back --
    abi::emit_load_symbol_to_reg(emitter, scratch, "_ser_root_unnumbered", 0);
    abi::emit_load_symbol_to_reg(emitter, result, "_ser_value_counter", 0);
    match emitter.target.arch {
        Arch::AArch64 => emitter.instruction(&format!("sub {result}, {result}, {scratch}")), // step back when the mark is set
        Arch::X86_64 => emitter.instruction(&format!("sub {result}, {scratch}")), // step back when the mark is set
    }
    abi::emit_store_reg_to_symbol(emitter, result, "_ser_value_counter", 0);
    abi::emit_store_zero_to_symbol(emitter, "_ser_root_unnumbered", 0);
    // -- guard callback execution, then restore state before returning or rethrowing --
    abi::emit_frame_slot_address(emitter, result, TAG);
    emit_guarded_cleanup_call(emitter, "__rt_serialize_guarded_dispatch", result, PENDING);
    // -- publish the finished stream, or free its grown buffer when a hook threw, then reinstate
    //    the enclosing stream --
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_serialize_stream_finish");
    abi::emit_frame_slot_address(emitter, arg0, STREAM);
    abi::emit_call_label(emitter, "__rt_strbuf_release");
    abi::emit_jump(emitter, "__rt_serialize_stream_closed");
    emitter.label("__rt_serialize_stream_finish");
    abi::emit_frame_slot_address(emitter, arg0, STREAM);
    abi::emit_call_label(emitter, "__rt_strbuf_finish_owned");
    let (stream_pointer, stream_length) = abi::string_result_regs(emitter);
    abi::store_at_offset(emitter, stream_pointer, POINTER);
    abi::store_at_offset(emitter, stream_length, LENGTH);
    emitter.label("__rt_serialize_stream_closed");
    abi::load_at_offset(emitter, result, OUTER);
    abi::emit_store_reg_to_symbol(emitter, result, "_ser_stream", 0);
    abi::load_at_offset(emitter, result, LEGACY);
    abi::emit_branch_if_int_result_nonzero(emitter, "__rt_serialize_context_restored");
    // -- release this call's identity map, then reinstate the enclosing call's registry --
    abi::emit_load_symbol_to_reg(emitter, result, "_ser_obj_map", 0);
    abi::emit_call_label(emitter, "__rt_decref_hash");
    for (symbol, offset) in [("_ser_value_counter", COUNTER), ("_ser_obj_map", MAP)] {
        abi::load_at_offset(emitter, result, offset);
        abi::emit_store_reg_to_symbol(emitter, result, symbol, 0);
    }
    emitter.label("__rt_serialize_context_restored");
    abi::load_at_offset(emitter, result, LEGACY);
    abi::emit_store_reg_to_symbol(emitter, result, "_ser_legacy_active", 0);
    abi::load_at_offset(emitter, result, PENDING);
    abi::emit_branch_if_int_result_zero(emitter, "__rt_serialize_context_return");
    abi::emit_store_reg_to_symbol(emitter, result, "_exc_value", 0);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_jump(emitter, "__rt_throw_current");
    emitter.label("__rt_serialize_context_return");
    let (pointer, length) = abi::string_result_regs(emitter);
    abi::load_at_offset(emitter, pointer, POINTER);
    abi::load_at_offset(emitter, length, LENGTH);
    abi::emit_frame_restore(emitter, FRAME);
    abi::emit_return(emitter);

    // -- adapt the protected unary callback to the raw serializer ABI --
    emitter.blank();
    emitter.label_global("__rt_serialize_guarded_dispatch");
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, abi::int_arg_reg_name(emitter.target, 0), 8);
    abi::load_at_offset(emitter, scratch, 8);
    for (index, offset) in [0, 8, 16].into_iter().enumerate() {
        abi::emit_load_from_address(emitter, abi::int_arg_reg_name(emitter.target, index), scratch, offset);
    }
    abi::emit_call_label(emitter, "__rt_serialize_value");
    abi::load_at_offset(emitter, scratch, 8);
    let (pointer, length) = abi::string_result_regs(emitter);
    abi::emit_store_to_address(emitter, pointer, scratch, TAG - POINTER);
    abi::emit_store_to_address(emitter, length, scratch, TAG - LENGTH);
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// The public entry opens its own stream before the guarded dispatch, then either publishes
    /// the finished slice as an owned string or frees the grown buffer when a hook threw, and
    /// reinstates the enclosing stream on both exits, on every supported target.
    #[test]
    fn public_entry_owns_and_releases_its_output_stream() {
        for name in ["macos-aarch64", "ios-arm64", "ios-sim-arm64", "linux-aarch64", "linux-x86_64"] {
            let mut emitter = Emitter::new(Target::parse(name).unwrap());
            emit(&mut emitter);
            let asm = emitter.output();
            let (entry, _) = asm.split_once("__rt_serialize_guarded_dispatch:").unwrap();
            let init = entry.find("__rt_strbuf_init").unwrap();
            let dispatch = entry.find("__rt_cleanup_invoke").unwrap();
            let release = entry.find("__rt_strbuf_release").unwrap();
            let finish = entry.find("__rt_strbuf_finish_owned").unwrap();
            let closed = entry.find("__rt_serialize_stream_closed:").unwrap();
            assert!(init < dispatch && dispatch < release && release < finish && finish < closed, "{name}");
            // Three accesses: save the outer stream, install this one, reinstate the outer one.
            assert!(entry.matches("ser_stream").count() >= 3, "{name}: save, install, and reinstate the outer stream");
        }
    }
}
