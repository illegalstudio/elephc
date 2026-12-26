//! Purpose:
//! Grows a scratch-backed byte window before a read or an external chunk copy.
//!
//! Called from:
//! - Native line and stream accumulation around reads and filters.
//!
//! Key details:
//! - Retires the full scratch reservation before transferring its initialized prefix.

use crate::{Arch, Emitter, RecordOffset, exception_state, frame_owners, gc_frame_slots, owner_records};

/// Initial reservation for an unbounded line read.
pub const LINE_INITIAL_CAPACITY: usize = 4_096;
/// Bytes requested by one read-all stream iteration.
pub const STREAM_READ_CHUNK_BYTES: usize = 4_096;
/// Initial reservation for a read-all stream, large enough for two ordinary chunks.
pub const STREAM_INITIAL_CAPACITY: usize = 2 * STREAM_READ_CHUNK_BYTES;

/// Identifies the buffer, initialized prefix and capacity slots in one native frame.
#[derive(Clone, Copy)]
pub struct WindowSlots {
    /// Frame offset of the current accumulation buffer.
    pub buffer: usize,
    /// Frame offset of the initialized prefix length.
    pub used: usize,
    /// Frame offset of the reserved capacity.
    pub capacity: usize,
}

/// Identifies a window and the actual bytes an external read returned.
pub struct ConcatWindow {
    /// Accumulation window whose ownership is transferred during growth.
    pub slots: WindowSlots,
    /// Frame offset of the incoming chunk pointer.
    pub chunk: usize,
    /// Frame offset of the actual bytes the caller will copy.
    pub length: usize,
}

const STREAM_READ_OWNER: owner_records::Context<'static> = owner_records::Context {
    head: exception_state::CALL_FRAME_CHAIN.symbol(),
    cleanup: "__rt_stream_read_cleanup_window",
    visitor: "__rt_gc_stream_read_window",
};

/// Mutable accumulation owner and native activation for either stream read mode.
pub struct StreamReadWindow {
    /// Window and chunk positions used by the copy and growth loops.
    pub window: ConcatWindow,
    frame: usize,
    activation: usize,
    owner: usize,
}

impl StreamReadWindow {
    /// Selects the compiler's native slots and appends the owner activation to the frame.
    pub fn new(arch: Arch, bounded: bool) -> Self {
        let (buffer, used, capacity, chunk, length, original_frame) = match (arch, bounded) {
            (Arch::AArch64, false) => (16, 24, 48, 32, 40, 96),
            (Arch::AArch64, true) => (24, 32, 56, 40, 48, 96),
            (Arch::X86_64, false) => (24, 32, 56, 40, 48, 80),
            (Arch::X86_64, true) => (32, 40, 64, 48, 56, 96),
        };
        let frame = original_frame + owner_records::RECORD_BYTES;
        let (activation, owner) = match arch {
            Arch::AArch64 => (original_frame - 16, buffer),
            Arch::X86_64 => (0, frame - 16 - buffer),
        };
        let window = ConcatWindow { slots: WindowSlots { buffer, used, capacity }, chunk, length };
        Self { window, frame, activation, owner }
    }

    /// Returns the full frame reservation for the native prologue and epilogue.
    pub fn frame_bytes(&self) -> usize { self.frame }

    /// Publishes an activation that tracks the actual buffer slot through growth.
    pub fn emit_publish(&self, emitter: &mut impl Emitter) {
        let data = emitter.int_result_reg();
        emitter.emit_temporary_stack_address(data, self.owner);
        owner_records::publish_stack(emitter, data, self.activation, STREAM_READ_OWNER);
    }

    /// Removes the activation once the completed bytes transfer to the caller.
    pub fn emit_detach(&self, emitter: &mut impl Emitter) {
        let record = emitter.secondary_scratch_reg();
        emitter.emit_temporary_stack_address(record, self.activation);
        owner_records::unlink_record(emitter, STREAM_READ_OWNER.head);
    }
}

/// Drops the current accumulation and returns any abandoned scratch reservation.
pub fn emit_stream_read_callbacks(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    let data = emitter.secondary_scratch_reg();
    let (pointer, length) = emitter.string_result_regs();
    emitter.label_global(STREAM_READ_OWNER.cleanup);
    emitter.emit_frame_prologue(32);
    emitter.emit_reg_move(data, emitter.int_arg_reg_name(0));
    frame_owners::emit_take_addressed(emitter, data, RecordOffset::new(0));
    emitter.emit_store_to_sp(result, 0);
    emitter.emit_reg_move(pointer, result);
    emitter.emit_load_int_immediate(length, 0);
    emitter.emit_call_label("__rt_concat_publish");
    emitter.emit_load_temporary_stack_slot(result, 0);
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.emit_frame_restore(32);
    emitter.emit_return();
    gc_frame_slots::emit_native_frame_owners(emitter, STREAM_READ_OWNER.visitor, &[0]);
}

/// Grows the accumulation buffer if needed and reloads the byte pair for the copy loop.
pub fn emit_ensure(emitter: &mut impl Emitter, frame: ConcatWindow, ready: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    let ConcatWindow { slots, chunk, length } = frame;
    let WindowSlots { used, capacity, .. } = slots;
    // -- compare the actual returned byte count with the accumulation window --
    if arm {
        emitter.instruction(&format!("ldr x9, [sp, #{used}]"));                 // read the already accumulated byte count
        emitter.instruction(&format!("ldr x10, [sp, #{length}]"));              // inspect the clamped actual chunk length
        emitter.instruction("add x9, x9, x10");                                 // compute the space required before any byte is copied
        emitter.instruction(&format!("ldr x10, [sp, #{capacity}]"));            // compare with the reserved accumulation capacity
        emitter.instruction("cmp x9, x10");                                     // an expanding filter can exceed the requested read size
        emitter.instruction(&format!("b.ls {ready}"));                          // retain the current window when it already fits
        emitter.instruction(&format!("str x9, [sp, #{capacity}]"));             // grow to cover the actual bytes returned
        emit_move_window(emitter, slots);
        emitter.label(ready);
        emitter.instruction(&format!("ldr x1, [sp, #{chunk}]"));                // restore the source pointer after growth clobbered result registers
        emitter.instruction(&format!("ldr x2, [sp, #{length}]"));               // restore the actual chunk length for the copy loop
        emitter.instruction(&format!("ldr x9, [sp, #{used}]"));                 // restore the destination prefix offset
    } else {
        emitter.instruction(&format!("mov r8, QWORD PTR [rbp - {used}]"));      // read the already accumulated byte count
        emitter.instruction(&format!("add r8, QWORD PTR [rbp - {length}]"));    // include the clamped actual chunk length
        emitter.instruction(&format!("cmp r8, QWORD PTR [rbp - {capacity}]"));  // compare actual output with the reserved window
        emitter.instruction(&format!("jbe {ready}"));                           // no allocation is needed when the chunk fits
        emitter.instruction(&format!("mov QWORD PTR [rbp - {capacity}], r8"));  // grow to cover every returned byte
        emit_move_window(emitter, slots);
        emitter.label(ready);
        emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {chunk}]"));    // restore the source pointer after growth clobbered result registers
        emitter.instruction(&format!("mov rdx, QWORD PTR [rbp - {length}]"));   // restore the actual chunk length for the copy loop
        emitter.instruction(&format!("mov r8, QWORD PTR [rbp - {used}]"));      // restore the destination prefix offset
    }
}

/// Capacity policy before issuing the next native read.
pub enum ReadAhead {
    /// Read one byte and double the capacity if full.
    Byte,
    /// Reserve a chunk, with an optional frame slot for the caller's byte limit.
    Chunk { bytes: usize, limit: Option<usize> },
}

/// Ensures capacity for the next read while preserving the initialized prefix.
pub fn emit_ensure_before_read(
    emitter: &mut impl Emitter,
    slots: WindowSlots,
    request: ReadAhead,
    ready: &str,
) {
    let (bytes, limit, chunk) = match request {
        ReadAhead::Byte => (1, None, false),
        ReadAhead::Chunk { bytes, limit } => (bytes, limit, true),
    };
    let WindowSlots { used, capacity, .. } = slots;
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr x9, [sp, #{used}]"));             // load the used prefix
            emitter.instruction(&format!("add x9, x9, #{bytes}"));              // include the next request
            if let Some(limit) = limit {
                emitter.instruction(&format!("ldr x10, [sp, #{limit}]"));       // load the caller's byte limit
                emitter.instruction("cmp x9, x10");                             // compare the next request with the limit
                emitter.instruction("csel x9, x9, x10, lt");                    // cap the request
            }
            emitter.instruction(&format!("ldr x10, [sp, #{capacity}]"));        // load the reserved capacity
            emitter.instruction("cmp x9, x10");                                 // check whether the request fits
            emitter.instruction(&format!("b.ls {ready}"));                      // skip growth for a fitting request
            emitter.instruction("lsl x10, x10, #1");                            // double the reserved capacity
            if chunk {
                emitter.instruction("cmp x10, x9");                             // compare the doubled capacity with the chunk request
                emitter.instruction("csel x10, x10, x9, hi");                   // reserve at least the required size
            }
            if let Some(limit) = limit {
                emitter.instruction(&format!("ldr x11, [sp, #{limit}]"));       // reload the caller's byte limit
                emitter.instruction("cmp x10, x11");                            // check the increased capacity against the limit
                emitter.instruction("csel x10, x10, x11, lt");                  // keep the reservation within the limit
            }
            emitter.instruction(&format!("str x10, [sp, #{capacity}]"));        // publish the new capacity for growth
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov r8, QWORD PTR [rbp - {used}]"));  // load the used prefix
            emitter.instruction(&format!("add r8, {bytes}"));                   // include the next request
            if let Some(limit) = limit {
                emitter.instruction(&format!("mov r9, QWORD PTR [rbp - {limit}]")); // load the caller's byte limit
                emitter.instruction("cmp r8, r9");                              // compare the next request with the limit
                emitter.instruction("cmovg r8, r9");                            // cap the request
            }
            emitter.instruction(&format!("mov r9, QWORD PTR [rbp - {capacity}]")); // load the reserved capacity
            emitter.instruction("cmp r8, r9");                                  // check whether the request fits
            emitter.instruction(&format!("jbe {ready}"));                       // skip growth for a fitting request
            emitter.instruction("add r9, r9");                                  // double the reserved capacity
            if chunk {
                emitter.instruction("cmp r9, r8");                              // compare the doubled capacity with the chunk request
                emitter.instruction("cmovb r9, r8");                            // reserve at least the required size
            }
            if let Some(limit) = limit {
                emitter.instruction(&format!("mov r10, QWORD PTR [rbp - {limit}]")); // reload the caller's byte limit
                emitter.instruction("cmp r9, r10");                             // check the increased capacity against the limit
                emitter.instruction("cmovg r9, r10");                           // keep the reservation within the limit
            }
            emitter.instruction(&format!("mov QWORD PTR [rbp - {capacity}], r9")); // publish the new capacity for growth
        }
    }
    emit_move_window(emitter, slots);
    emitter.label(ready);
}

/// Relinquishes the old scratch window and publishes the grown buffer.
fn emit_move_window(emitter: &mut impl Emitter, slots: WindowSlots) {
    let WindowSlots { buffer, used, capacity } = slots;
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction(&format!("ldr x1, [sp, #{buffer}]"));               // return the old concat scratch reservation
        emitter.instruction("mov x2, #0");                                      // release the full scratch window before moving to heap storage
        emitter.emit_call_label("__rt_concat_publish");
        emitter.instruction(&format!("ldr x0, [sp, #{buffer}]"));               // preserve the existing accumulation bytes during growth
        emitter.instruction(&format!("ldr x1, [sp, #{used}]"));                 // copy only the initialized prefix
        emitter.instruction(&format!("ldr x2, [sp, #{capacity}]"));             // allocate room for the full actual chunk
        emitter.emit_call_label("__rt_concat_grow");
        emitter.instruction(&format!("str x0, [sp, #{buffer}]"));               // publish the grown accumulation buffer
    } else {
        emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {buffer}]"));   // return the old concat scratch reservation
        emitter.instruction("xor edx, edx");                                    // release the full scratch window before moving to heap storage
        emitter.emit_call_label("__rt_concat_publish");
        emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {buffer}]"));   // preserve the existing accumulation bytes during growth
        emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {used}]"));     // copy only the initialized prefix
        emitter.instruction(&format!("mov rsi, QWORD PTR [rbp - {capacity}]")); // allocate room for the full actual chunk
        emitter.emit_call_label("__rt_concat_grow");
        emitter.instruction(&format!("mov QWORD PTR [rbp - {buffer}], rax"));   // publish the grown accumulation buffer
    }
}

/// Discards a read chunk by rewinding scratch storage or retiring a heap owner.
/// The current string result contains the chunk pointer. Some callers reload it from their frame.
pub fn emit_discard_chunk(emitter: &mut impl Emitter, spill: Option<usize>) {
    // -- first return the scratch window, then release any owned chunk --
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x2, #0");                                  // return the entire temporary window
            emitter.instruction("bl __rt_concat_publish");                      // rewind only a scratch-backed chunk
            if let Some(spill) = spill {
                emitter.instruction(&format!("ldr x0, [sp, #{spill}]"));        // pass the saved chunk to the release helper
            } else {
                emitter.instruction("mov x0, x1");                              // pass the published pointer to the release helper
            }
        }
        Arch::X86_64 => {
            emitter.instruction("xor edx, edx");                                // return the entire temporary window
            emitter.instruction("call __rt_concat_publish");                    // rewind only a scratch-backed chunk
            if let Some(spill) = spill {
                emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {spill}]")); // reload the chunk saved for release
            }
        }
    }
    emitter.emit_call_label("__rt_decref_any");
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Stream accumulation starts with two ordinary read chunks and line reads share one chunk.
    #[test]
    fn native_read_capacities_keep_their_growth_relationship() {
        assert_eq!(LINE_INITIAL_CAPACITY, STREAM_READ_CHUNK_BYTES);
        assert_eq!(STREAM_INITIAL_CAPACITY, 2 * STREAM_READ_CHUNK_BYTES);
    }
}
