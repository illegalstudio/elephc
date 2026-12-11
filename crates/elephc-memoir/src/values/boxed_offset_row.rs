//! Purpose:
//! Builds packed two-element rows from an owned cell and an integer offset.
//!
//! Called from:
//! - Native regex result emitters.
//!
//! Key details:
//! - The caller prepares the first cell and retires the separate array owner.

use crate::{Arch, Emitter};

/// Stack-relative slots used to construct a packed boxed offset row.
pub struct BoxedOffsetRow {
    /// Slot for the raw packed array owner.
    pub array: usize,
    /// Owns the first cell on entry and receives the boxed row.
    pub value: usize,
    /// Holds the unboxed integer offset.
    pub offset: usize,
}

impl BoxedOffsetRow {
    /// Allocates the array before the caller installs the first cell.
    pub fn emit_allocate(&self, emitter: &mut impl Emitter) {
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction("mov x0, #2");                              // capacity for [value, offset]
                emit_allocate_capture_array(emitter, CaptureArrayLayout::Mixed);
                emitter.instruction(&format!("str x0, [sp, #{}]", self.array)); // save the offset-capture row pointer
            }
            Arch::X86_64 => {
                emitter.instruction("mov edi, 2");                              // capacity for [value, offset]
                emit_allocate_capture_array(emitter, CaptureArrayLayout::Mixed);
                emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", self.array)); // save the offset-capture row pointer
            }
        }
    }

    /// Installs the owned first cell, boxes the offset, then boxes the complete row.
    pub fn emit_box(&self, emitter: &mut impl Emitter) {
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.instruction(&format!("ldr x9, [sp, #{}]", self.array)); // reload the row array
                emitter.instruction(&format!("ldr x10, [sp, #{}]", self.value)); // reload the boxed value cell
                emitter.instruction("str x10, [x9, #24]");                      // store row[0] = boxed value
                emitter.instruction("mov x11, #1");                             // row length after storing the value cell
                emitter.instruction("str x11, [x9]");                           // publish row length 1
                crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::INT); // select the integer runtime tag
                emitter.instruction(&format!("ldr x1, [sp, #{}]", self.offset)); // load the absolute or unmatched offset
                emitter.instruction("mov x2, xzr");                             // integer payload has no high word
                emitter.instruction("bl __rt_mixed_from_value");                // box the integer offset
                emitter.instruction(&format!("ldr x9, [sp, #{}]", self.array)); // reload the row array
                emitter.instruction("str x0, [x9, #32]");                       // store row[1] = boxed offset
                emitter.instruction("mov x11, #2");                             // row length after storing both cells
                emitter.instruction("str x11, [x9]");                           // publish row length 2
                crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::INDEXED_ARRAY); // select the indexed-array runtime tag
                emitter.instruction(&format!("ldr x1, [sp, #{}]", self.array)); // load the row array for boxing
                emitter.instruction("mov x2, xzr");                             // indexed-array payload has no high word
                emitter.instruction("bl __rt_mixed_from_value");                // box the offset-capture row as Mixed
                emitter.instruction(&format!("str x0, [sp, #{}]", self.value)); // save the boxed [value, offset] cell
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", self.array)); // reload the row array
                emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", self.value)); // reload the boxed value cell
                emitter.instruction("mov QWORD PTR [r9 + 24], r10");            // store row[0] = boxed value
                emitter.instruction("mov QWORD PTR [r9], 1");                   // publish row length 1
                emitter.instruction("xor eax, eax");                            // runtime value tag 0 = integer
                emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", self.offset)); // load the absolute or unmatched offset
                emitter.instruction("xor esi, esi");                            // integer payload has no high word
                emitter.instruction("call __rt_mixed_from_value");              // box the integer offset
                emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {}]", self.array)); // reload the row array
                emitter.instruction("mov QWORD PTR [r9 + 32], rax");            // store row[1] = boxed offset
                emitter.instruction("mov QWORD PTR [r9], 2");                   // publish row length 2
                crate::emit_load_value_tag(emitter, "rax", crate::ValueTag::INDEXED_ARRAY); // select the indexed-array runtime tag
                emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {}]", self.array)); // load the row array for boxing
                emitter.instruction("xor esi, esi");                            // indexed-array payload has no high word
                emitter.instruction("call __rt_mixed_from_value");              // box the offset-capture row as Mixed
                emitter.instruction(&format!("mov QWORD PTR [rsp + {}], rax", self.value)); // save the boxed [value, offset] cell
            }
        }
    }
}

/// Stamps the packed Mixed header using the capture emitter's scratch registers.
fn emit_mixed_header(emitter: &mut impl Emitter, array_reg: &str) {
    super::array_header::emit_array_value_type_stamp(emitter, array_reg, crate::ValueTag::MIXED);
}

/// Packed storage used by a regex result.
pub enum CaptureArrayLayout {
    /// One-word slots that own boxed captures.
    Mixed,
    /// Two-word string pairs.
    String,
}

/// Allocates an empty capture array with the capacity already in native argument zero.
pub fn emit_allocate_capture_array(emitter: &mut impl Emitter, layout: CaptureArrayLayout) {
    use super::packed_slots::{self, PackedSlotWidth};

    let width = match layout {
        CaptureArrayLayout::Mixed => PackedSlotWidth::Word,
        CaptureArrayLayout::String => PackedSlotWidth::Pair,
    };
    let stride = match emitter.arch() {
        Arch::AArch64 => "x1",
        Arch::X86_64 => "esi",
    };
    packed_slots::emit_load_slot_width(emitter, stride, width);
    emitter.emit_call_label("__rt_array_new");
    if matches!(layout, CaptureArrayLayout::Mixed) {
        let result = emitter.int_result_reg();
        emit_mixed_header(emitter, result);
    }
}

/// Installs the first array owner for a capture group and leaves its index in x12 or r10.
pub fn emit_publish_initial_capture_row(emitter: &mut impl Emitter, table: usize, index: usize) {
    let result = emitter.int_result_reg();
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.emit_load_temporary_stack_slot("x9", table);
            emitter.emit_load_temporary_stack_slot("x12", index);
            emitter.instruction("lsl x10, x12, #3");                            // scale the captured group index
            emitter.instruction("str x0, [x9, x10]");                           // publish the newly allocated group row
        }
        Arch::X86_64 => CaptureRowOwner::Indexed { table, index }.emit_publish(emitter, result),
    }
}

/// Locates an owned capture row in a stack slot or a native vector of row pointers.
pub enum CaptureRowOwner {
    /// One packed array pointer staged relative to the active stack pointer.
    Stack(usize),
    /// An entry selected by a stack-local index into a native row vector.
    Indexed {
        /// Slot containing the native vector.
        table: usize,
        /// Slot containing the current row index.
        index: usize,
    },
}

impl CaptureRowOwner {
    /// Appends the boxed cell, publishes the possibly grown row and retires the temporary owner.
    pub fn emit_append_and_retire(self, emitter: &mut impl Emitter, cell: usize) {
        let array = emitter.int_arg_reg_name(0);
        let value = emitter.int_arg_reg_name(1);
        let result = emitter.int_result_reg();
        self.emit_load(emitter, array);
        emitter.emit_load_temporary_stack_slot(value, cell);
        emitter.emit_call_label("__rt_array_push_refcounted");
        self.emit_publish(emitter, result);
        emitter.emit_load_temporary_stack_slot(result, cell);
        emitter.emit_call_label("__rt_decref_mixed");
    }

    /// Reads the current array pointer before handing it to the packed append helper.
    fn emit_load(&self, emitter: &mut impl Emitter, array: &str) {
        match *self {
            Self::Stack(slot) => emitter.emit_load_temporary_stack_slot(array, slot),
            Self::Indexed { table, index } => {
                Self::emit_select(emitter, table, index);
                emitter.instruction(match emitter.arch() {
                    Arch::AArch64 => "ldr x0, [x9, x11]",
                    Arch::X86_64 => "mov rdi, QWORD PTR [r9 + r10 * 8]",
                });                                                             // borrow the selected row for append
            }
        }
    }

    /// Publishes the updated array pointer before the temporary cell can be released.
    fn emit_publish(&self, emitter: &mut impl Emitter, result: &str) {
        match *self {
            Self::Stack(slot) => emitter.emit_store_to_sp(result, slot),
            Self::Indexed { table, index } => {
                Self::emit_select(emitter, table, index);
                emitter.instruction(match emitter.arch() {
                    Arch::AArch64 => "str x0, [x9, x11]",
                    Arch::X86_64 => "mov QWORD PTR [r9 + r10 * 8], rax",
                });                                                             // publish the selected row after growth
            }
        }
    }

    /// Rematerializes the native row-vector address before and after the nested allocation.
    fn emit_select(emitter: &mut impl Emitter, table: usize, index: usize) {
        match emitter.arch() {
            Arch::AArch64 => {
                emitter.emit_load_temporary_stack_slot("x9", table);
                emitter.emit_load_temporary_stack_slot("x10", index);
                emitter.instruction("lsl x11, x10, #3");                        // scale the selected pointer index
            }
            Arch::X86_64 => {
                emitter.emit_load_temporary_stack_slot("r9", table);
                emitter.emit_load_temporary_stack_slot("r10", index);
            }
        }
    }
}

/// Boxes a staged row, publishes the boxed owner and retires the raw array lease.
pub fn emit_box_owned_capture_row(emitter: &mut impl Emitter, array: usize, boxed: usize) {
    let result = emitter.int_result_reg();
    crate::emit_load_value_tag(emitter, result, crate::ValueTag::INDEXED_ARRAY);
    let payload = super::mixed_boxing::payload_registers(emitter).low;
    emitter.emit_load_temporary_stack_slot(payload, array);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("mov x2, xzr");                                 // the array pointer has no high word
        }
        Arch::X86_64 => {
            emitter.instruction("xor esi, esi");                                // clear the array box's high word
        }
    }
    super::mixed_boxing::emit_prepared(emitter);
    emitter.emit_store_to_sp(result, boxed);
    emit_release_capture_row(emitter, array);
}

/// Retires a raw row lease after the boxed row has acquired independent ownership.
pub fn emit_release_capture_row(emitter: &mut impl Emitter, array: usize) {
    emitter.emit_load_temporary_stack_slot(emitter.int_result_reg(), array);
    emitter.emit_call_label("__rt_decref_array");
}
