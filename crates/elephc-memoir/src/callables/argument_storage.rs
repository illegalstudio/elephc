//! Purpose:
//! Builds and retires framed packed argument vectors.
//!
//! Called from:
//! - Native callback adapters with a packed argument vector.
//!
//! Key details:
//! - Boxing holds its own reference, so both owners must be consumed.

use crate::{abi, frame_owners, values::array_header, Arch, Emitter, FrameOffset, RecordOffset, ValueTag};
use crate::values::mixed_transfer::{ResultShape, emit_discard_owned_box};

/// Native representation of one borrowed method callback argument.
#[derive(Clone, Copy)]
pub enum MethodCallbackOperand {
    /// One integer or pointer word.
    Word,
    /// A native string pointer and length.
    String,
}

impl MethodCallbackOperand {
    /// Counts the incoming native words.
    fn words(self) -> usize {
        match self { Self::Word => 1, Self::String => 2 }
    }
}

/// Stack storage for a method callback's borrowed operands and independently boxed temporaries.
pub struct MethodCallbackFrame {
    raw_offsets: Vec<(usize, MethodCallbackOperand)>,
    boxed_offsets: Vec<Option<usize>>,
    return_offset: usize,
    /// Saved link register on targets that keep the return address in a register.
    pub return_address_offset: usize,
    /// Total frame size rounded to the native stack alignment.
    pub total_bytes: usize,
}

impl MethodCallbackFrame {
    /// Lays out raw argument words, optional Mixed owners, and the result spill.
    pub fn new(
        arguments: impl ExactSizeIterator<Item = MethodCallbackOperand>,
        boxed_arguments: impl Iterator<Item = bool>,
    ) -> Self {
        // The first word belongs to the receiver or called-class id.
        let mut offset = 8;
        let mut raw_offsets = Vec::with_capacity(arguments.len());
        for argument in arguments {
            raw_offsets.push((offset, argument));
            offset += argument.words() * 8;
        }
        let boxed_offsets = boxed_arguments.map(|boxed| {
            boxed.then(|| {
                let slot = offset;
                offset += 8;
                slot
            })
        }).collect();
        let return_offset = offset;
        let return_address_offset = return_offset + 16;
        Self {
            raw_offsets,
            boxed_offsets,
            return_offset,
            return_address_offset,
            total_bytes: (return_address_offset + 8).next_multiple_of(16),
        }
    }

    /// Returns the ABI word index of the environment after the visible arguments.
    pub fn environment_index(&self) -> usize {
        self.raw_offsets.iter().map(|(_, operand)| operand.words()).sum()
    }

    /// Saves the caller's visible arguments before any nested boxing calls.
    pub fn emit_save_visible(&self, emitter: &mut impl Emitter) {
        let mut reg_index = 0;
        for &(offset, operand) in &self.raw_offsets {
            for word in 0..operand.words() {
                emitter.emit_store_to_sp(emitter.int_arg_reg_name(reg_index), offset + word * 8);
                reg_index += 1;
            }
        }
    }

    /// Saves the receiver or the called-class id selected by the compiler.
    pub fn emit_save_receiver(&self, emitter: &mut impl Emitter, register: &str) {
        emitter.emit_store_to_sp(register, 0);
    }

    /// Loads each borrowed input that needs boxing, then publishes the independent Mixed owner.
    pub fn emit_box_arguments<E: Emitter>(
        &self, emitter: &mut E, mut box_argument: impl FnMut(&mut E, usize),
    ) {
        for (index, ((offset, operand), boxed)) in self.raw_offsets.iter().zip(&self.boxed_offsets).enumerate() {
            let Some(boxed) = boxed else { continue; };
            match operand {
                MethodCallbackOperand::Word => {
                    emitter.emit_load_temporary_stack_slot(emitter.int_result_reg(), *offset);
                }
                MethodCallbackOperand::String => {
                    let (ptr, len) = emitter.string_result_regs();
                    emitter.emit_load_temporary_stack_slot(ptr, *offset);
                    emitter.emit_load_temporary_stack_slot(len, *offset + 8);
                }
            }
            box_argument(emitter, index);
            emitter.emit_store_to_sp(emitter.int_result_reg(), *boxed);
        }
    }

    /// Reloads the receiver followed by boxed or borrowed visible arguments for the method call.
    pub fn emit_load_target(&self, emitter: &mut impl Emitter) {
        emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(0), 0);
        let mut reg_index = 1;
        for (&(offset, operand), boxed) in self.raw_offsets.iter().zip(&self.boxed_offsets) {
            let (offset, words) = boxed.map_or((offset, operand.words()), |slot| (slot, 1));
            for word in 0..words {
                emitter.emit_load_temporary_stack_slot(emitter.int_arg_reg_name(reg_index), offset + word * 8);
                reg_index += 1;
            }
        }
    }

    /// Preserves a non-aliasing result while consuming the wrapper's boxed operands.
    pub fn emit_retire_boxed_arguments(&self, emitter: &mut impl Emitter, result: ResultShape<'_>) {
        let mut boxed = self.boxed_offsets.iter().flatten().peekable();
        if boxed.peek().is_none() {
            return;
        }
        let (low, high) = match result {
            ResultShape::Word | ResultShape::OwnedWord => (emitter.int_result_reg(), None),
            ResultShape::Float => (emitter.float_result_reg(), None),
            ResultShape::String => {
                let (ptr, len) = emitter.string_result_regs();
                (ptr, Some(len))
            }
            ResultShape::Pair(low, high) => (low, Some(high)),
        };
        emitter.emit_store_to_sp(low, self.return_offset);
        if let Some(high) = high {
            emitter.emit_store_to_sp(high, self.return_offset + 8);
        }
        for &offset in boxed {
            emitter.emit_load_temporary_stack_slot(emitter.int_result_reg(), offset);
            emit_discard_owned_box(emitter);
        }
        emitter.emit_load_temporary_stack_slot(low, self.return_offset);
        if let Some(high) = high {
            emitter.emit_load_temporary_stack_slot(high, self.return_offset + 8);
        }
    }
}

/// Loads a native bridge argument's Mixed words into the boxing ABI registers.
///
/// The argument index is in x9/r9 and the vector base is in x11/r11. The base is clobbered.
pub fn emit_load_bridge_argument(emitter: &mut impl Emitter) {
    use crate::layout::{emit_load_mixed_high, emit_load_mixed_low, MIXED_CELL_SIZE};

    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov x12, #{MIXED_CELL_SIZE}"));       // stride of a native argument
            emitter.instruction("mul x13, x9, x12");                            // byte offset of the indexed argument
            emitter.instruction("add x11, x11, x13");                           // address of the indexed argument
            emitter.instruction("ldr x0, [x11, #0]");                           // load the tag word
            emit_load_mixed_low(emitter, "x1", "x11");
            emit_load_mixed_high(emitter, "x2", "x11");
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("imul rax, r9, {MIXED_CELL_SIZE}"));   // byte offset of the indexed argument
            emitter.instruction("add r11, rax");                                // address of the indexed argument
            emit_load_mixed_low(emitter, "rdi", "r11");
            emit_load_mixed_high(emitter, "rsi", "r11");
            emitter.instruction("mov rax, QWORD PTR [r11 + 0]");                // load the tag word
        }
    }
}

/// Allocates an indexed argument array of boxed Mixed cells.
///
/// The requested capacity must already be in the first native integer argument register.
pub fn emit_allocate_mixed_array(emitter: &mut impl Emitter) {
    let element_size = abi::int_arg_reg_name(emitter, 1);
    abi::emit_load_int_immediate(emitter, element_size, 8);
    abi::emit_call_label(emitter, "__rt_array_new");
    let result = abi::int_result_reg(emitter);
    array_header::emit_array_value_type_stamp(emitter, result, ValueTag::MIXED);
}

/// One callback's raw or boxed argument vector stored in a native frame slot.
#[derive(Clone, Copy)]
pub struct FramedArguments(pub FrameOffset);

impl FramedArguments {
    /// Allocates a fixed-capacity Mixed vector and publishes the raw owner in the frame.
    pub fn emit_allocate(self, emitter: &mut impl Emitter, capacity: i64) {
        abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter, 0), capacity);
        emit_allocate_mixed_array(emitter);
        abi::store_at_offset(emitter, abi::int_result_reg(emitter), self.0.bytes());
    }

    /// Retains a framed borrow and appends the new owner to the vector.
    pub fn emit_append_borrowed(self, emitter: &mut impl Emitter, cell: FrameOffset) {
        let result = abi::int_result_reg(emitter);
        abi::load_at_offset(emitter, result, cell.bytes());
        abi::emit_call_label(emitter, "__rt_incref");
        abi::load_at_offset(emitter, result, cell.bytes());
        self.emit_append_result(emitter);
    }

    /// Takes an independent frame owner and transfers it into the vector.
    pub fn emit_append_owned(self, emitter: &mut impl Emitter, cell: FrameOffset) {
        frame_owners::emit_take(emitter, cell);
        self.emit_append_result(emitter);
    }

    /// Appends the owner in the native result register.
    fn emit_append_result(self, emitter: &mut impl Emitter) {
        let result = abi::int_result_reg(emitter);
        let arg0 = abi::int_arg_reg_name(emitter, 0);
        let arg1 = abi::int_arg_reg_name(emitter, 1);
        abi::emit_reg_move(emitter, arg1, result);
        abi::load_at_offset(emitter, arg0, self.0.bytes());
        abi::emit_call_label(emitter, "__rt_array_push_int");
        abi::store_at_offset(emitter, result, self.0.bytes());
    }

    /// Replaces the raw vector with its boxed owner in the same frame slot.
    pub fn emit_box(self, emitter: &mut impl Emitter) {
        let result = abi::int_result_reg(emitter);
        abi::load_at_offset(emitter, result, self.0.bytes());
        emit_box_owned_container(emitter, result, result, ValueTag::INDEXED_ARRAY, |emitter| {
            abi::emit_call_label(emitter, "__rt_decref_any");
        });
        abi::store_at_offset(emitter, result, self.0.bytes());
    }
}

/// Two addressed owner slots shared by recursive array callback frames.
pub struct CallbackOwners;

impl CallbackOwners {
    /// Record offset of the boxed callback result.
    pub const RESULT: usize = 0;
    /// Record offset of the raw or boxed argument vector.
    pub const ARGUMENTS: usize = 8;

    /// Transfers one fresh cell into an unused packed slot and publishes the initialized prefix.
    pub fn emit_store_element(emitter: &mut impl Emitter, array: &str, cell: &str, index: usize) {
        crate::values::packed_slots::emit_store_packed_word(emitter, array, cell, index);
        crate::values::packed_slots::emit_publish_length_immediate(emitter, array, index as i64 + 1);
    }

    /// Transfers the argument owner to the consuming callback ABI.
    pub fn emit_take_arguments(emitter: &mut impl Emitter, record: &str) {
        frame_owners::emit_take_addressed(emitter, record, RecordOffset::new(Self::ARGUMENTS));
        abi::emit_reg_move(emitter, abi::int_arg_reg_name(emitter, 1), abi::int_result_reg(emitter));
    }

    /// Publishes the callback result and takes the slot before destructor-capable retirement.
    pub fn emit_retire_result(emitter: &mut impl Emitter, record: &str) {
        let result = abi::int_result_reg(emitter);
        emitter.emit_store_to_address(result, record, Self::RESULT);
        frame_owners::emit_take_addressed(emitter, record, RecordOffset::new(Self::RESULT));
        abi::emit_call_label(emitter, "__rt_decref_mixed");
    }
}

/// Boxes one owned argument container and retires its independent raw owner.
pub fn emit_box_owned_container<E, R>(
    emitter: &mut E,
    container: &str,
    destination: &str,
    tag: ValueTag,
    release_container: R,
)
where
    E: Emitter,
    R: FnOnce(&mut E),
{
    abi::emit_push_reg(emitter, container);
    match emitter.arch() {
        Arch::AArch64 => {
            abi::emit_reg_move(emitter, "x1", container);
            abi::emit_load_int_immediate(emitter, "x0", tag.raw() as i64);
            abi::emit_load_int_immediate(emitter, "x2", 0);
        }
        Arch::X86_64 => {
            abi::emit_reg_move(emitter, "rdi", container);
            abi::emit_load_int_immediate(emitter, "rax", tag.raw() as i64);
            abi::emit_load_int_immediate(emitter, "rsi", 0);
        }
    }
    abi::emit_call_label(emitter, "__rt_mixed_from_value");
    let result = abi::int_result_reg(emitter);
    abi::emit_push_reg(emitter, result);
    emitter.emit_load_temporary_stack_slot(result, 16);
    release_container(emitter);
    abi::emit_pop_reg(emitter, destination);
    emitter.emit_release_temporary_stack(16);
}

/// Appends a cell supplied in the native argument registers, then consumes its staged owner.
pub fn emit_append_owned_cell(emitter: &mut impl Emitter, array: usize, cell: usize) {
    abi::emit_call_label(emitter, "__rt_array_push_refcounted");
    emit_save_owner(emitter, array);
    emit_load_owner(emitter, cell);
    abi::emit_call_label(emitter, "__rt_decref_any");
}

/// Appends an owned boxed cell from registers and returns the possibly grown array.
pub fn emit_append_owned_cell_from_registers(
    emitter: &mut impl Emitter,
    array: &str,
    cell: &str,
    destination: &str,
) {
    abi::emit_push_reg(emitter, cell);
    match emitter.arch() {
        Arch::AArch64 => {
            abi::emit_reg_move(emitter, "x0", array);
            abi::emit_reg_move(emitter, "x1", cell);
        }
        Arch::X86_64 => {
            abi::emit_reg_move(emitter, "rdi", array);
            abi::emit_reg_move(emitter, "rsi", cell);
        }
    }
    abi::emit_call_label(emitter, "__rt_array_push_refcounted");
    let result = abi::int_result_reg(emitter);
    abi::emit_push_reg(emitter, result);
    emitter.emit_load_temporary_stack_slot(result, 16);
    abi::emit_call_label(emitter, "__rt_decref_mixed");
    abi::emit_pop_reg(emitter, destination);
    emitter.emit_release_temporary_stack(16);
}

/// Boxes a completed argument array and retires its separate raw owner.
pub fn emit_box_arguments(emitter: &mut impl Emitter, array: usize, boxed: usize) {
    let result = abi::int_result_reg(emitter);
    emit_load_owner(emitter, array);
    emit_box_owned_container(
        emitter,
        result,
        result,
        ValueTag::INDEXED_ARRAY,
        |emitter| abi::emit_call_label(emitter, "__rt_decref_any"),
    );
    emit_save_owner(emitter, boxed);
}

/// Loads an owned value in the native result register.
fn emit_load_owner(emitter: &mut impl Emitter, slot: usize) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("ldr x0, [sp, #{slot}]")), // reload an ARM frame owner
        Arch::X86_64 => emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {slot}]")), // reload an x86 frame owner
    }
}

/// Stores the current owner before another native operation can observe the frame.
fn emit_save_owner(emitter: &mut impl Emitter, slot: usize) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("str x0, [sp, #{slot}]")), // publish the ARM frame owner
        Arch::X86_64 => emitter.instruction(&format!("mov QWORD PTR [rbp - {slot}], rax")), // publish the x86 frame owner
    }
}
