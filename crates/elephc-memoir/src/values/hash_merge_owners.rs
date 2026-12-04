//! Purpose:
//! Roots the partially built hash and owned projections of a recursive merge.
//!
//! Called from:
//! - Native array_merge_recursive emission on both architectures.
//!
//! Key details:
//! - Borrowed operands never occupy collector-visible owner slots.
//! - Hash growth preserves the result's header while replacing its entry allocation.
//! - The result and unretired projections stay rooted while a destructor runs.

use super::hash_payload::{self, StringSlotStore};
use crate::{Arch, Emitter, RecordOffset, exception_state, frame_owners, gc_frame_slots, owner_records};

/// amr_box_value: wrap a single runtime value into a new one-element list hash {0: value}.
/// Input:  x0 = value tag, x1 = value low word, x2 = value high word
/// Output: x0 = new owned hash whose only entry is integer key 0 -> the (retained) value
pub fn emit_amr_box_value(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::X86_64 {
        emit_amr_box_value_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: amr_box_value ---");
    emitter.label_global("__rt_amr_box_value");
    emitter.instruction("sub sp, sp, #48");                                     // allocate the box-value stack frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // set up the new frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the value tag
    emitter.instruction("str x1, [sp, #8]");                                    // save the value low word
    emitter.instruction("str x2, [sp, #16]");                                   // save the value high word
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::STRING); // is the value a string?
    emitter.instruction("b.eq __rt_amr_box_value_persist");                     // strings are persisted as an independent copy
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::INDEXED_ARRAY);                                          // is the value below the heap-backed tag range?
    emitter.instruction("b.lt __rt_amr_box_value_new");                         // scalar values need no retain
    crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::MIXED);                                          // is the value above the heap-backed tag range?
    emitter.instruction("b.gt __rt_amr_box_value_new");                         // non-heap tags need no retain
    hash_payload::emit_retain_staged_pointer(emitter, 8);
    emitter.instruction("b __rt_amr_box_value_new");                            // continue to wrapper allocation
    emitter.label("__rt_amr_box_value_persist");
    hash_payload::emit_persist_staged_string(emitter, 8, StringSlotStore::Separate);
    emitter.label("__rt_amr_box_value_new");
    emitter.instruction("mov x0, #8");                                          // initial capacity for the wrapper hash
    crate::emit_load_value_tag(emitter, "x1", crate::ValueTag::MIXED);                                          // value_type 7 = mixed
    emitter.instruction("bl __rt_hash_new");                                    // create the wrapper hash, x0 = wrapper
    emitter.instruction("mov x1, #0");                                          // integer key 0 for the single entry
    emitter.instruction("mov x2, #-1");                                         // key_hi = -1 marks an integer key
    emitter.instruction("ldr x3, [sp, #8]");                                    // value low word
    emitter.instruction("ldr x4, [sp, #16]");                                   // value high word
    emitter.instruction("ldr x5, [sp, #0]");                                    // value runtime tag
    emitter.instruction("bl __rt_hash_set");                                    // insert the value at key 0, x0 = wrapper (maybe realloc)
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // deallocate the stack frame
    emitter.instruction("ret");                                                 // return the wrapper hash in x0
}

/// x86_64 Linux implementation of `__rt_amr_box_value`.
/// Input:  rdi = value tag, rsi = value low word, rdx = value high word
/// Output: rax = new owned one-element list hash {0: value}
fn emit_amr_box_value_linux_x86_64(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: amr_box_value ---");
    emitter.label_global("__rt_amr_box_value");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("sub rsp, 32");                                         // reserve local slots for the value triple
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the value tag
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the value low word
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the value high word
    crate::emit_compare_value_tag(emitter, "rdi", crate::ValueTag::STRING); // is the value a string?
    emitter.instruction("je __rt_amr_box_value_persist");                       // strings are persisted as an independent copy
    crate::emit_compare_value_tag(emitter, "rdi", crate::ValueTag::INDEXED_ARRAY);                                          // is the value below the heap-backed tag range?
    emitter.instruction("jl __rt_amr_box_value_new");                           // scalar values need no retain
    crate::emit_compare_value_tag(emitter, "rdi", crate::ValueTag::MIXED);                                          // is the value above the heap-backed tag range?
    emitter.instruction("jg __rt_amr_box_value_new");                           // non-heap tags need no retain
    hash_payload::emit_retain_staged_pointer(emitter, 16);
    emitter.instruction("jmp __rt_amr_box_value_new");                          // continue to wrapper allocation
    emitter.label("__rt_amr_box_value_persist");
    hash_payload::emit_persist_staged_string(emitter, 16, StringSlotStore::Separate);
    emitter.label("__rt_amr_box_value_new");
    emitter.instruction("mov rdi, 8");                                          // initial capacity for the wrapper hash
    crate::emit_load_value_tag(emitter, "rsi", crate::ValueTag::MIXED);                                          // value_type 7 = mixed
    emitter.instruction("call __rt_hash_new");                                  // create the wrapper hash, rax = wrapper
    emitter.instruction("mov rdi, rax");                                        // wrapper hash pointer for hash_set
    emitter.instruction("mov rsi, 0");                                          // integer key 0 for the single entry
    emitter.instruction("mov rdx, -1");                                         // key_hi = -1 marks an integer key
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // value low word
    emitter.instruction("mov r8, QWORD PTR [rbp - 24]");                        // value high word
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // value runtime tag
    emitter.instruction("call __rt_hash_set");                                  // insert the value at key 0, rax = wrapper (maybe realloc)
    emitter.instruction("add rsp, 32");                                         // release the local slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the wrapper hash in rax
}

const CONTEXT: owner_records::Context<'static> = owner_records::Context {
    head: exception_state::CALL_FRAME_CHAIN.symbol(),
    cleanup: "__rt_amr_cleanup_owners",
    visitor: "__rt_gc_amr_owners",
};

/// Distinguishes the accumulated value from the incoming value at a collision.
pub enum MergeOperand {
    /// Value already present in the result.
    Existing,
    /// Value from the current input.
    Incoming,
}

/// Collector-visible slots in one recursive merge activation.
pub struct MergeHashOwners {
    frame: usize,
    record: usize,
    result: usize,
    projections: [usize; 2],
}

impl MergeHashOwners {
    /// Selects the slot locations relative to the stack base for this target.
    pub fn new(arch: Arch) -> Self {
        match arch {
            Arch::AArch64 => Self {
                frame: 192 + owner_records::RECORD_BYTES,
                record: 192,
                result: 16,
                projections: [136, 144],
            },
            Arch::X86_64 => {
                let frame = 160 + owner_records::RECORD_BYTES;
                Self { frame, record: 0, result: frame - 24, projections: [frame - 144, frame - 152] }
            }
        }
    }

    /// Returns the complete frame reservation, including the owner activation.
    pub fn frame_bytes(&self) -> usize { self.frame }

    /// Links the new result owner and initializes both optional projection slots.
    pub fn emit_publish(&self, emitter: &mut impl Emitter) {
        self.emit_store_result(emitter);
        let stack = if emitter.arch() == Arch::AArch64 { "sp" } else { "rsp" };
        for offset in self.projections {
            emitter.emit_store_zero_to_address(stack, offset);
        }
        let data = emitter.int_result_reg();
        emitter.emit_temporary_stack_address(data, 0);
        owner_records::publish_stack(emitter, data, self.record, CONTEXT);
    }

    /// Publishes the current hash result from its canonical result register.
    pub fn emit_store_result(&self, emitter: &mut impl Emitter) {
        emitter.emit_store_to_sp(emitter.int_result_reg(), self.result);
    }

    /// Adopts one fresh projection alongside the operand slot the PHP merge policy selected.
    pub fn emit_adopt_projection(&self, emitter: &mut impl Emitter, operand: MergeOperand) {
        emitter.emit_store_to_sp(emitter.int_result_reg(), self.projections[operand as usize]);
    }

    /// Clears each projection before retiring it, leaving the others anchored if release throws.
    pub fn emit_retire_projections(&self, emitter: &mut impl Emitter) {
        for offset in self.projections {
            frame_owners::emit_take_stack(emitter, RecordOffset::new(offset));
            emitter.emit_call_label("__rt_decref_any");
        }
    }

    /// Detaches the activation and transfers the completed hash to the caller.
    pub fn emit_finish(&self, emitter: &mut impl Emitter) {
        let record = emitter.secondary_scratch_reg();
        emitter.emit_temporary_stack_address(record, self.record);
        owner_records::unlink_record(emitter, CONTEXT.head);
        frame_owners::emit_take_stack(emitter, RecordOffset::new(self.result));
    }

    /// Emits unwind retirement and exact traversal over the slots that can hold owners.
    pub fn emit_callbacks(&self, emitter: &mut impl Emitter) {
        let offsets = [self.projections[0], self.projections[1], self.result];
        let owners = offsets.map(|offset| (offset, "__rt_decref_any"));
        frame_owners::emit_addressed_unwind_cleanup(emitter, CONTEXT.cleanup, &owners);
        gc_frame_slots::emit_native_frame_owners(emitter, CONTEXT.visitor, &offsets);
    }
}
