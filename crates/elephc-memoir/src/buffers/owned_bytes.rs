//! Purpose:
//! Owns allocation, replacement and retirement of temporary byte buffers.
//!
//! Called from:
//! - Compiler runtime emitters that assemble transient records before publishing or writing them.
//!
//! Key details:
//! - Feature emitters choose buffer contents and capacity, while Memoir owns the heap lifetime.
//! - Prefix-preserving growth adopts the replacement before retiring the displaced block.

use crate::{Arch, Emitter};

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

/// Allocates the byte count already held in the integer result register.
pub fn emit_allocate(emitter: &mut impl Emitter) {
    emitter.emit_call_label("__rt_heap_alloc");
}

/// Releases one definitely owned byte buffer.
pub fn emit_release(emitter: &mut impl Emitter, pointer: &str) {
    let result = emitter.int_result_reg();
    if pointer != result {
        emitter.emit_reg_move(result, pointer);
    }
    emitter.emit_call_label("__rt_heap_free");
}

/// Releases a byte buffer only when it is a live heap allocation.
pub fn emit_release_safe(emitter: &mut impl Emitter, pointer: &str) {
    let result = emitter.int_result_reg();
    if pointer != result {
        emitter.emit_reg_move(result, pointer);
    }
    emitter.emit_call_label("__rt_heap_free_safe");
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
            emitter.instruction(&format!("jz {done}"));                        // finish once no byte remains
            emitter.instruction(&format!(
                "movzx {}, BYTE PTR [{}]",
                registers.byte, registers.source
            ));                                                                 // load one initialized byte
            emitter.instruction(&format!(
                "mov BYTE PTR [{}], {}",
                registers.destination, registers.byte_low
            ));                                                                 // append it to the replacement
            emitter.instruction(&format!("add {}, 1", registers.source));      // advance the old cursor
            emitter.instruction(&format!("add {}, 1", registers.destination)); // advance the replacement cursor
            emitter.instruction(&format!("sub {}, 1", registers.count));       // one fewer initialized byte remains
            emitter.emit_jump(copy);
            emitter.label(done);
            emitter.instruction(&format!("xchg {result}, {}", registers.base)); // adopt the replacement and select the old block
        }
    }
    emitter.emit_call_label("__rt_heap_free");
}
