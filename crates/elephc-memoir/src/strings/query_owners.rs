//! Purpose:
//! Publishes the native owners that survive recursive query-string formatting.
//!
//! Called from:
//! - The query-string entry and recursive walker in the compiler's runtime emitter.
//!
//! Key details:
//! - An unwind can abandon several nested prefixes and the shared output buffer.
//! - Only independently owned hashes are visible to the collector.

use crate::{
    Arch, Emitter, FrameOffset, RecordOffset, cleanup_preserve, exception_state, frame_owners,
    gc_frame_slots, owner_records,
};
use super::concat_cursor::{self, SavedConcatCursor};

const OUTPUT_CONTEXT: owner_records::Context<'static> = owner_records::Context {
    head: exception_state::CALL_FRAME_CHAIN.symbol(),
    cleanup: "__rt_http_query_cleanup_output",
    visitor: "__rt_gc_http_query_output",
};
const WALK_CONTEXT: owner_records::Context<'static> = owner_records::Context {
    head: exception_state::CALL_FRAME_CHAIN.symbol(),
    cleanup: "__rt_http_query_cleanup_walk",
    visitor: "__rt_gc_http_query_walk",
};

/// Frame position of the entry's owned root hash.
pub const OUTPUT_HASH: FrameOffset = FrameOffset::new(16);
/// Frame position of the entry's scratch checkpoint.
pub const OUTPUT_CURSOR: FrameOffset = FrameOffset::new(104);
/// Frame position of the walk's owned temporary key path.
pub const WALK_NAME: FrameOffset = FrameOffset::new(88);
/// Frame position of the walk's owned nested hash.
pub const WALK_HASH: FrameOffset = FrameOffset::new(120);
/// Additional aligned storage for publishing each activation.
pub const ACTIVATION_BYTES: usize = owner_records::RECORD_BYTES;

/// Publishes the entry's initialized output buffer and nullable owned hash.
pub fn emit_publish_output(emitter: &mut impl Emitter) {
    emit_publish(emitter, OUTPUT_CURSOR, OUTPUT_CONTEXT);
}

/// Saves the scratch cursor before opening the output buffer.
pub fn emit_save_cursor(emitter: &mut impl Emitter) {
    SavedConcatCursor::Frame(OUTPUT_CURSOR).emit_save(emitter, emitter.secondary_scratch_reg());
}

/// Publishes a walk's initially empty owner slots.
pub fn emit_publish_walk(emitter: &mut impl Emitter) {
    frame_owners::emit_clear(emitter, WALK_NAME);
    frame_owners::emit_clear(emitter, WALK_HASH);
    emit_publish(emitter, WALK_HASH, WALK_CONTEXT);
}

/// Takes the activation off the unwind and collector chains after retiring its owners.
pub fn emit_detach(emitter: &mut impl Emitter) {
    let record = emitter.secondary_scratch_reg();
    emitter.emit_temporary_stack_address(record, 0);
    owner_records::unlink_record(emitter, exception_state::CALL_FRAME_CHAIN.symbol());
}

/// Emits the cleanup and collector callbacks shared by all recursive walks.
pub fn emit_callbacks(emitter: &mut impl Emitter, buffer: FrameOffset) {
    let name = WALK_HASH.bytes() - WALK_NAME.bytes();
    frame_owners::emit_addressed_unwind_cleanup(
        emitter, WALK_CONTEXT.cleanup, &[(name, "__rt_heap_free_safe"), (0, "__rt_decref_hash")],
    );
    gc_frame_slots::emit_native_frame_owners(emitter, WALK_CONTEXT.visitor, &[0]);

    let hash = OUTPUT_CURSOR.bytes() - OUTPUT_HASH.bytes();
    let descriptor = OUTPUT_CURSOR.bytes() - buffer.bytes();
    let data = emitter.secondary_scratch_reg();
    let arg = emitter.int_arg_reg_name(0);
    emitter.label_global(OUTPUT_CONTEXT.cleanup);
    emitter.emit_frame_prologue(32);
    emitter.store_at_offset(arg, 8);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("add x0, x0, #{descriptor}")), // address the abandoned buffer descriptor
        Arch::X86_64 => emitter.instruction(&format!("add rdi, {descriptor}")), // address the abandoned buffer descriptor
    }
    emitter.emit_call_label("__rt_strbuf_release");
    emitter.load_at_offset(data, 8);
    frame_owners::emit_take_addressed(emitter, data, RecordOffset::new(hash));
    let result = emitter.int_result_reg();
    cleanup_preserve::emit_unary_cleanup_preserving_exception(emitter, "__rt_decref_hash", result);
    emitter.load_at_offset(data, 8);
    emitter.emit_load_from_address(result, data, 0);
    concat_cursor::emit_write(emitter, result);
    emitter.emit_frame_restore(32);
    emitter.emit_return();

    gc_frame_slots::emit_native_frame_owners(emitter, OUTPUT_CONTEXT.visitor, &[hash]);
}

/// Publishes an owner activation reserved at the low end of the current native frame.
fn emit_publish(
    emitter: &mut impl Emitter, anchor: FrameOffset, context: owner_records::Context<'static>,
) {
    let data = emitter.int_result_reg();
    emitter.emit_frame_slot_address(data, anchor.bytes());
    owner_records::publish_stack(emitter, data, 0, context);
}
