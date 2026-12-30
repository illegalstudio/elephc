//! Purpose:
//! Allocates and addresses temporary native vectors of two-word offset pairs.
//!
//! Called from:
//! - Compiler emitters that pass frame-owned offset vectors to native matchers.
//!
//! Key details:
//! - The caller supplies the pair count and handles failure and retirement.
//! - The pointer slot is published only after size validation and allocation.

use crate::{Arch, Emitter};
use crate::native_offset_pairs::{END_BYTES, PAIR_BYTES};

/// Bytes occupied by one native regex offset pair.
pub const PAIR_SIZE: usize = PAIR_BYTES;
const PAIR_SHIFT: u32 = PAIR_SIZE.trailing_zeros();

/// Selects one signed word of a native offset pair.
#[derive(Clone, Copy)]
pub enum Field {
    /// Inclusive match start or lower search bound.
    Start,
    /// Exclusive match end or upper search bound.
    End,
}

impl Field {
    /// Projects this field from a stack-resident pair.
    pub const fn stack_offset(self, pair: usize) -> usize {
        pair + match self {
            Self::Start => 0,
            Self::End => END_BYTES,
        }
    }

    /// Loads this field from the selected pair.
    pub fn emit_load(self, emitter: &mut impl Emitter, destination: &str, pair: &str) {
        emitter.emit_load_from_address(destination, pair, self.stack_offset(0));
    }

    /// Stores this field in the selected pair before passing it to the native provider.
    pub fn emit_store(self, emitter: &mut impl Emitter, pair: &str, source: &str) {
        emitter.emit_store_to_address(source, pair, self.stack_offset(0));
    }

    /// Clears this field before passing the pair to the native provider.
    pub fn emit_zero(self, emitter: &mut impl Emitter, pair: &str) {
        emitter.emit_store_zero_to_address(pair, self.stack_offset(0));
    }
}

/// Converts a pair index to a byte offset within a vector.
pub fn emit_scale_index(emitter: &mut impl Emitter, scaled: &str, index: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("lsl {scaled}, {index}, #{PAIR_SHIFT}"));// scale the index in offset-pair units
        }
        Arch::X86_64 => {
            if scaled != index {
                emitter.instruction(&format!("mov {scaled}, {index}"));         // preserve the unscaled index
            }
            emitter.instruction(&format!("shl {scaled}, {PAIR_SHIFT}"));        // scale the index in offset-pair units
        }
    }
}

/// Loads an indexed pair from an inline vector whose base is relative to the stack pointer.
pub fn emit_load_stack_indexed(
    emitter: &mut impl Emitter, slot: usize, offset: &str, start: &str, end: &str,
) {
    emit_scale_index(emitter, offset, offset);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("add {offset}, {offset}, #{slot}"));   // address the indexed pair in the frame
            emitter.instruction(&format!("ldr {start}, [sp, {offset}]"));       // load the signed start offset
            emitter.instruction(&format!("add {offset}, {offset}, #{END_BYTES}"));// step to the end offset word
            emitter.instruction(&format!("ldr {end}, [sp, {offset}]"));         // load the signed end offset
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("add {offset}, {slot}"));              // address the indexed pair in the frame
            emitter.instruction(&format!("mov {start}, QWORD PTR [rsp + {offset}]"));// load the signed start offset
            emitter.instruction(&format!("mov {end}, QWORD PTR [rsp + {offset} + {END_BYTES}]"));// load the signed end offset
        }
    }
}

/// Branches if the start at an already scaled byte offset represents a matched group.
pub fn emit_branch_if_indexed_start_nonnegative(
    emitter: &mut impl Emitter, base: &str, offset: &str, scratch: &str, label: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {scratch}, [{base}, {offset}]")); // load the indexed start word
            emitter.instruction(&format!("cmp {scratch}, #0"));                 // a negative start denotes an unmatched capture
            emitter.instruction(&format!("b.ge {label}"));                      // stop at a participating capture
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp QWORD PTR [{base} + {offset}], 0"));// a negative start denotes an unmatched capture
            emitter.instruction(&format!("jge {label}"));                       // stop at a participating capture
        }
    }
}

/// Reserves a libc-owned offset vector and stores it relative to the current stack pointer.
pub fn emit_allocate(emitter: &mut impl Emitter, count: &str, slot: usize, failure: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            let overflow_shift = u64::BITS - PAIR_SHIFT;
            emitter.instruction(&format!("lsr x10, {count}, #{overflow_shift}")); // check whether the byte count would overflow
            emitter.instruction(&format!("cbnz x10, {failure}"));               // preserve the caller's allocation failure path
            emit_scale_index(emitter, "x0", count);
            emitter.bl_c("malloc");
            emitter.instruction(&format!("cbz x0, {failure}"));                 // leave an unsuccessful allocation unpublished
            emitter.instruction(&format!("str x0, [sp, #{slot}]"));             // save the allocated vector in the frame
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov r10, {count}"));                  // keep the pair count for the allocation argument
            let overflow_shift = u64::BITS - PAIR_SHIFT;
            emitter.instruction(&format!("shr r10, {overflow_shift}"));         // check whether the byte count would overflow
            emitter.instruction(&format!("jnz {failure}"));                     // preserve the caller's allocation failure path
            emit_scale_index(emitter, "rdi", count);
            emitter.bl_c("malloc");
            emitter.instruction("test rax, rax");                               // check the allocation result before publication
            emitter.instruction(&format!("jz {failure}"));                      // keep the caller's vector slot unchanged on failure
            emitter.instruction(&format!("mov QWORD PTR [rsp + {slot}], rax")); // save the allocated vector in the frame
        }
    }
}
