//! Purpose:
//! Owns allocation, replacement and retirement of temporary byte buffers.
//!
//! Called from:
//! - Compiler runtime emitters that assemble transient records before publishing or writing them.
//!
//! Key details:
//! - Feature emitters choose buffer contents and capacity, while Memoir owns the heap lifetime.
//! - Prefix-preserving growth adopts the replacement before retiring the displaced block.

use crate::activation_records::{GUARD_BYTES, GUARD_OWNER};
use crate::{Arch, Emitter, RecordOffset, frame_owners, guarded_owners};

/// Runtime target for releasing a possibly borrowed or null heap-backed byte owner.
pub const SAFE_RELEASE_SYMBOL: &str = "__rt_heap_free_safe";

/// Target registers used while replacing a byte buffer and preserving its initialized prefix.
pub struct PrefixGrowth<'a> {
    pub base: &'a str,
    pub cursor: &'a str,
    pub count: &'a str,
    pub source: &'a str,
    pub destination: &'a str,
    pub byte: &'a str,
    pub byte_low: &'a str,
    pub swap: &'a str,
}

/// Publishes an ordinary frame that only owns byte buffers and a file descriptor.
pub fn emit_reader_guard(emitter: &mut impl Emitter, offset: usize, cleanup: &str) {
    use crate::activation_records::{FrameActivation, emit_push_frame};
    emit_push_frame(emitter, crate::FrameOffset::new(offset), FrameActivation {
        head: crate::exception_state::CALL_FRAME_CHAIN.symbol(),
        cleanup: Some(cleanup), reader: None, visitor: None, caller_line: None,
    });
}

/// Detaches a completed reader before transferring or releasing its buffers.
pub fn emit_detach_reader(emitter: &mut impl Emitter, offset: usize) {
    emitter.emit_frame_slot_address(emitter.int_arg_reg_name(0), offset);
    emitter.emit_call_label("__rt_exception_unguard_owned");
}

/// Drains the two nullable byte owners on an abandoned reader frame.
/// Leaves the descriptor in the first scratch register for the host's close policy.
pub fn emit_reader_unwind(
    a: &mut crate::portable::Asm<'_, impl Emitter>, buffers: [usize; 2], descriptor: usize,
) {
    let frame = a.arg(0);
    let base = a.t[0];
    a.store(frame, 8);
    for slot in buffers {
        a.load(base, 8);
        a.subi(base, slot as u32);
        a.load_word(a.ret, base, 0);
        emit_release_safe_result(a.e);
    }
    a.load(base, 8);
    a.subi(base, descriptor as u32);
    a.load_word(base, base, 0);
}

/// Doubles a full byte buffer, publishing the replacement before retiring the old bytes.
pub fn emit_double_full_buffer(
    a: &mut crate::portable::Asm<'_, impl Emitter>, buffer: usize, size: usize, remaining: usize,
) {
    let [t0, t1, t2, t3, t4, _] = a.t;
    let ret = a.ret;
    a.load(ret, size);
    a.add(ret, ret);
    emit_allocate(a.e);
    a.li(t1, 0);
    a.load(t2, buffer);
    a.load(t3, size);
    a.append_bytes(ret, t1, t2, t3, [t4, t0]);
    a.load(t0, buffer);
    a.store(ret, buffer);
    a.load(t1, size);
    a.store(t1, remaining);
    a.mov(ret, t0);
    emit_release(a.e, ret);
}

/// Allocates the byte count already held in the integer result register.
pub fn emit_allocate(emitter: &mut impl Emitter) {
    emitter.emit_call_label("__rt_heap_alloc");
}

/// Allocates one native word per prefix, including the empty prefix, within the row size bound.
/// The count remains in its source register and must differ from the allocator's result register.
pub fn emit_allocate_prefix_row(emitter: &mut impl Emitter, count: &str, overflow: &str) {
    let result = emitter.int_result_reg();
    assert_ne!(count, result);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("lsr x9, {count}, #59"));              // check the row size before adding the empty prefix
            emitter.instruction(&format!("cbnz x9, {overflow}"));               // report the allocation overflow
            emitter.instruction(&format!("add x0, {count}, #1"));               // reserve the empty prefix's cell
            emitter.instruction("lsl x0, x0, #3");                              // convert the word count to bytes
        }
        Arch::X86_64 => {
            emitter.emit_reg_move(result, count);
            emitter.instruction("shr rax, 59");                                 // check the row size before computing the byte count
            emitter.instruction(&format!("jnz {overflow}"));                    // report the allocation overflow
            emitter.instruction(&format!("lea rax, [{count} * 8 + 8]"));        // count the prefixes including the empty one
        }
    }
    emit_allocate(emitter);
}

/// Releases one definitely owned byte buffer.
pub fn emit_release(emitter: &mut impl Emitter, pointer: &str) {
    let result = emitter.int_result_reg();
    if pointer != result {
        emitter.emit_reg_move(result, pointer);
    }
    emitter.emit_call_label("__rt_heap_free");
}

/// Guards the raw buffer in the result register while a PHP callback may unwind.
pub fn emit_guard(emitter: &mut impl Emitter, cleanup: &str) {
    emitter.emit_reserve_temporary_stack(GUARD_BYTES);
    guarded_owners::emit_publish_at_stack(
        emitter, emitter.int_result_reg(), cleanup, emitter.secondary_scratch_reg(),
        RecordOffset::new(0), RecordOffset::new(GUARD_OWNER),
    );
}

/// Retires a raw buffer on normal return from a guarded callback.
pub fn emit_guarded_release(emitter: &mut impl Emitter) {
    guarded_owners::emit_detach_at_stack(emitter, RecordOffset::new(0));
    frame_owners::emit_take_stack(emitter, RecordOffset::new(GUARD_OWNER));
    emitter.emit_release_temporary_stack(GUARD_BYTES);
    emit_release(emitter, emitter.int_result_reg());
}

/// Emits the exceptional cleanup for a guard over an untyped byte allocation.
pub fn emit_unwind_release(emitter: &mut impl Emitter, cleanup: &str) {
    emitter.label_global(cleanup);
    let record = emitter.secondary_scratch_reg();
    emitter.emit_reg_move(record, emitter.int_arg_reg_name(0));
    frame_owners::emit_take_addressed(emitter, record, RecordOffset::new(GUARD_OWNER));
    emitter.emit_jump("__rt_heap_free");
}

/// Releases a byte buffer only when it is a live heap allocation.
pub fn emit_release_safe(emitter: &mut impl Emitter, pointer: &str) {
    let result = emitter.int_result_reg();
    if pointer != result {
        emitter.emit_reg_move(result, pointer);
    }
    emitter.emit_call_label(SAFE_RELEASE_SYMBOL);
}

/// Releases the heap-backed byte owner already in the target integer result register.
pub fn emit_release_safe_result(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    emit_release_safe(emitter, result);
}

/// Transfers control to the safe release routine for a byte owner.
pub fn emit_tail_release_safe(emitter: &mut impl Emitter, pointer: &str) {
    let result = emitter.int_result_reg();
    if pointer != result {
        emitter.emit_reg_move(result, pointer);
    }
    emitter.emit_jump(SAFE_RELEASE_SYMBOL);
}

/// Transfers control to the safe release routine for a result-register byte owner.
pub fn emit_tail_release_safe_result(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    emit_tail_release_safe(emitter, result);
}

/// Allocates the requested replacement, copies the initialized prefix and retires the old block.
///
/// The request is already in the integer result register. `base` and `cursor` must survive the
/// allocator call. The other registers are caller-saved scratch selected by the host emitter.
pub fn emit_grow_preserving_prefix(
    emitter: &mut impl Emitter,
    registers: PrefixGrowth<'_>,
    copy: &str,
    done: &str,
) {
    emit_allocate(emitter);
    let result = emitter.int_result_reg();
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!(
                "sub {}, {}, {}",
                registers.count, registers.cursor, registers.base
            ));                                                                 // count the initialized prefix
            emitter.emit_reg_move(registers.source, registers.base);
            emitter.emit_reg_move(registers.destination, result);
            emitter.instruction(&format!(
                "add {}, {}, {}",
                registers.cursor, result, registers.count
            ));                                                                 // preserve the logical cursor in the replacement
            emitter.label(&copy);
            emitter.instruction(&format!("cbz {}, {}", registers.count, done)); // stop after copying the initialized prefix
            emitter.instruction(&format!(
                "ldrb {}, [{}], #1",
                registers.byte, registers.source
            ));                                                                 // load one initialized byte
            emitter.instruction(&format!(
                "strb {}, [{}], #1",
                registers.byte, registers.destination
            ));                                                                 // append it to the replacement
            emitter.instruction(&format!("sub {}, {}, #1", registers.count, registers.count)); // one fewer initialized byte remains
            emitter.emit_jump(copy);
            emitter.label(done);
            emitter.emit_reg_move(registers.swap, registers.base);
            emitter.emit_reg_move(registers.base, result);
            emitter.emit_reg_move(result, registers.swap);
        }
        Arch::X86_64 => {
            emitter.emit_reg_move(registers.count, registers.cursor);
            emitter.instruction(&format!("sub {}, {}", registers.count, registers.base)); // count the initialized prefix
            emitter.emit_reg_move(registers.source, registers.base);
            emitter.emit_reg_move(registers.destination, result);
            emitter.instruction(&format!(
                "lea {}, [{} + {}]",
                registers.cursor, result, registers.count
            ));                                                                 // preserve the logical cursor in the replacement
            emitter.label(&copy);
            emitter.instruction(&format!("test {}, {}", registers.count, registers.count)); // has the whole initialized prefix moved?
            emitter.instruction(&format!("jz {done}"));                         // finish once no byte remains
            emitter.instruction(&format!(
                "movzx {}, BYTE PTR [{}]",
                registers.byte, registers.source
            ));                                                                 // load one initialized byte
            emitter.instruction(&format!(
                "mov BYTE PTR [{}], {}",
                registers.destination, registers.byte_low
            ));                                                                 // append it to the replacement
            emitter.instruction(&format!("add {}, 1", registers.source));       // advance the old cursor
            emitter.instruction(&format!("add {}, 1", registers.destination));  // advance the replacement cursor
            emitter.instruction(&format!("sub {}, 1", registers.count));        // one fewer initialized byte remains
            emitter.emit_jump(copy);
            emitter.label(done);
            emitter.instruction(&format!("xchg {result}, {}", registers.base)); // adopt the replacement and select the old block
        }
    }
    emitter.emit_call_label("__rt_heap_free");
}

/// Frame slots shared by the normal and exceptional exits of a temporary byte owner.
pub struct GuardedBlock {
    guard: usize,
    block: usize,
}

impl GuardedBlock {
    /// Binds the unwind record and its separate nullable block slot.
    pub const fn new(guard: usize, block: usize) -> Self {
        assert!(guard >= GUARD_BYTES && block > 0 && guard % 8 == 0 && block % 8 == 0);
        assert!(block <= guard - GUARD_BYTES || block > guard);
        Self { guard, block }
    }

    /// Arms the guard with no allocation yet.
    pub fn guard(&self, a: &mut crate::portable::Asm<'_, impl Emitter>, callback: &str) {
        let scratch = a.t[0];
        a.li(scratch, 0);
        a.store(scratch, self.block);
        emit_reader_guard(a.e, self.guard, callback);
    }

    /// Records the new block before any callback can throw.
    pub fn allocate(&self, a: &mut crate::portable::Asm<'_, impl Emitter>) {
        emit_allocate(a.e);
        a.store(a.ret, self.block);
    }

    /// Retires a successfully written block after detaching its guard.
    pub fn release(&self, a: &mut crate::portable::Asm<'_, impl Emitter>) {
        emit_detach_reader(a.e, self.guard);
        a.load(a.ret, self.block);
        emit_release(a.e, a.ret);
    }

    /// Releases the nullable owner in the interrupted frame.
    pub fn unwind(&self, a: &mut crate::portable::Asm<'_, impl Emitter>) {
        let base = a.t[0];
        a.mov(base, a.arg(0));
        a.subi(base, self.block as u32);
        a.load_word(a.ret, base, 0);
        emit_release_safe_result(a.e);
    }
}

/// Publishes both words of a successfully detached reader result.
pub fn emit_reader_result(
    a: &mut crate::portable::Asm<'_, impl Emitter>, out: usize, buffer: usize, size: usize,
) {
    let [record, pointer, length, ..] = a.t;
    a.load(record, out);
    a.load(pointer, buffer);
    a.load(length, size);
    a.store_word(pointer, record, 0);
    a.store_word(length, record, 8);
}
