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

    /// Builds a boxed pair, retaining the first cell and consuming the second cell's owner.
    pub fn emit_box_pair(self, emitter: &mut impl Emitter, first: FrameOffset, second: FrameOffset) {
        self.emit_allocate(emitter, 2);
        self.emit_append_borrowed(emitter, first);
        self.emit_append_owned(emitter, second);
        self.emit_box(emitter);
    }

    /// Calls a descriptor with the vector, clearing the owned slot before ownership transfers.
    pub fn emit_invoke_consuming(
        self, emitter: &mut impl Emitter, descriptor: FrameOffset, lexical_scope: FrameOffset,
    ) {
        for (index, slot) in [descriptor, self.0, lexical_scope].into_iter().enumerate() {
            abi::load_at_offset(emitter, abi::int_arg_reg_name(emitter, index), slot.bytes());
        }
        frame_owners::emit_clear(emitter, self.0);
        abi::emit_call_label(emitter, "__rt_callable_invoke_owned_args");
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


/// Joins the three ownership branches into the argument hash's native insertion ABI.
pub struct HashArgumentBranches<'a> {
    /// Borrowed native string requiring persistence.
    pub string: &'a str,
    /// Reference-cell or refcounted payload requiring a new lease.
    pub retained: &'a str,
    /// Immediate scalar transferred without touching the heap.
    pub scalar: &'a str,
    /// Common insertion after the payload has an owner.
    pub insert: &'a str,
}

/// Acquires the ownership required to insert a borrowed iterator entry in an argument hash.
///
/// The key and value offset pairs identify the already staged native words. The new table pointer
/// is written back because insertion may relocate the destination hash.
pub fn emit_insert_borrowed_argument_entry(
    emitter: &mut impl Emitter,
    hash_slot_off: usize,
    [key_ptr_off, key_len_off]: [usize; 2],
    [value_lo_off, value_hi_off, value_tag_off]: [usize; 3],
    branches: HashArgumentBranches<'_>,
) {
    let HashArgumentBranches {
        string: value_string_label,
        retained: value_ref_label,
        scalar: value_scalar_label,
        insert: insert_call_label,
    } = branches;
    match emitter.arch() {
        Arch::AArch64 => {
            // -- dispatch on the entry value's runtime tag --
            emitter.emit_load_temporary_stack_slot("x5", value_tag_off);
            crate::emit_compare_value_tag(emitter, "x5", crate::ValueTag::STRING);                                  // is the entry value a string (runtime tag 1)?
            emitter.instruction(&format!("b.eq {}", value_string_label));       // strings must be persisted before insertion
            crate::emit_compare_value_tag(
                emitter,
                "x5",
                crate::ValueTag::REFERENCE_CELL,
            );                                                                  // managed PHP references must keep their shared cell
            emitter.instruction(&format!("b.eq {}", value_ref_label));          // retain the cell for the variadic hash
            crate::emit_compare_value_tag(
                emitter,
                "x5",
                crate::ValueTag::INDEXED_ARRAY,
            );                                                                  // tags below 4 are plain scalar payloads
            emitter.instruction(&format!("b.lo {}", value_scalar_label));       // scalars are inserted unchanged
            crate::emit_compare_value_tag(emitter, "x5", crate::ValueTag::MIXED);                                  // check the refcounted tag range's upper bound
            emitter.instruction(&format!("b.hi {}", value_scalar_label));       // tags above 7 skip the retain and insert unchanged
            emitter.instruction(&format!("b {}", value_ref_label));             // tags 4-7 are refcounted heap values: retain first
            // -- string values: persist the bytes before they enter the hash --
            emitter.label(value_string_label);
            emitter.emit_load_temporary_stack_slot("x1", value_lo_off);
            emitter.emit_load_temporary_stack_slot("x2", value_hi_off);
            abi::emit_call_label(emitter, "__rt_str_persist");
            emitter.instruction("mov x3, x1");                                  // persisted string pointer becomes the value low word
            emitter.instruction("mov x4, x2");                                  // persisted string length becomes the value high word
            emitter.emit_load_temporary_stack_slot("x5", value_tag_off);
            emitter.instruction(&format!("b {}", insert_call_label));           // insert the persisted string entry
            // -- refcounted values: retain before aliasing into the hash --
            emitter.label(value_ref_label);
            emitter.emit_load_temporary_stack_slot("x0", value_lo_off);
            abi::emit_call_label(emitter, "__rt_incref");
            emitter.emit_load_temporary_stack_slot("x3", value_lo_off);
            emitter.emit_load_temporary_stack_slot("x4", value_hi_off);
            emitter.emit_load_temporary_stack_slot("x5", value_tag_off);
            emitter.instruction(&format!("b {}", insert_call_label));           // insert the retained heap entry
            // -- scalar values: reload the saved payload unchanged --
            emitter.label(value_scalar_label);
            emitter.emit_load_temporary_stack_slot("x3", value_lo_off);
            emitter.emit_load_temporary_stack_slot("x4", value_hi_off);
            emitter.emit_load_temporary_stack_slot("x5", value_tag_off);
            // -- common insert: hash, key, and value registers are staged --
            emitter.label(insert_call_label);
            emitter.emit_load_temporary_stack_slot("x0", hash_slot_off);
            emitter.emit_load_temporary_stack_slot("x1", key_ptr_off);
            emitter.emit_load_temporary_stack_slot("x2", key_len_off);
            abi::emit_call_label(emitter, "__rt_hash_set");
            abi::emit_store_to_address(emitter, "x0", "sp", hash_slot_off);
        }
        Arch::X86_64 => {
            // -- dispatch on the entry value's runtime tag --
            emitter.emit_load_temporary_stack_slot("r9", value_tag_off);
            crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::STRING);                                   // is the entry value a string (runtime tag 1)?
            emitter.instruction(&format!("je {}", value_string_label));         // strings must be persisted before insertion
            crate::emit_compare_value_tag(
                emitter,
                "r9",
                crate::ValueTag::REFERENCE_CELL,
            );                                                                  // managed PHP references must keep their shared cell
            emitter.instruction(&format!("je {}", value_ref_label));            // retain the cell for the variadic hash
            crate::emit_compare_value_tag(
                emitter,
                "r9",
                crate::ValueTag::INDEXED_ARRAY,
            );                                                                  // tags below 4 are plain scalar payloads
            emitter.instruction(&format!("jl {}", value_scalar_label));         // scalars are inserted unchanged
            crate::emit_compare_value_tag(emitter, "r9", crate::ValueTag::MIXED);                                   // check the refcounted tag range's upper bound
            emitter.instruction(&format!("jg {}", value_scalar_label));         // tags above 7 skip the retain and insert unchanged
            emitter.instruction(&format!("jmp {}", value_ref_label));           // tags 4-7 are refcounted heap values: retain first
            // -- string values: persist the bytes before they enter the hash --
            emitter.label(value_string_label);
            emitter.emit_load_temporary_stack_slot("rax", value_lo_off);
            emitter.emit_load_temporary_stack_slot("rdx", value_hi_off);
            abi::emit_call_label(emitter, "__rt_str_persist");
            emitter.instruction("mov rcx, rax");                                // persisted string pointer becomes the value low word
            emitter.instruction("mov r8, rdx");                                 // persisted string length becomes the value high word
            emitter.emit_load_temporary_stack_slot("r9", value_tag_off);
            emitter.instruction(&format!("jmp {}", insert_call_label));         // insert the persisted string entry
            // -- refcounted values: retain before aliasing into the hash --
            emitter.label(value_ref_label);
            emitter.emit_load_temporary_stack_slot("rax", value_lo_off);
            abi::emit_call_label(emitter, "__rt_incref");
            emitter.emit_load_temporary_stack_slot("rcx", value_lo_off);
            emitter.emit_load_temporary_stack_slot("r8", value_hi_off);
            emitter.emit_load_temporary_stack_slot("r9", value_tag_off);
            emitter.instruction(&format!("jmp {}", insert_call_label));         // insert the retained heap entry
            // -- scalar values: reload the saved payload unchanged --
            emitter.label(value_scalar_label);
            emitter.emit_load_temporary_stack_slot("rcx", value_lo_off);
            emitter.emit_load_temporary_stack_slot("r8", value_hi_off);
            emitter.emit_load_temporary_stack_slot("r9", value_tag_off);
            // -- common insert: hash, key, and value registers are staged --
            emitter.label(insert_call_label);
            emitter.emit_load_temporary_stack_slot("rdi", hash_slot_off);
            emitter.emit_load_temporary_stack_slot("rsi", key_ptr_off);
            emitter.emit_load_temporary_stack_slot("rdx", key_len_off);
            abi::emit_call_label(emitter, "__rt_hash_set");
            abi::emit_store_to_address(emitter, "rax", "rsp", hash_slot_off);
        }
    }
}

/// Retains Fiber start cells into the descriptor vector or a spilled variadic tail.
/// The tail specifies the source skip and the wrapper slot containing its destination.
/// Publish the length only after all stored cells hold independent references.
pub fn emit_copy_fiber_arguments<E: Emitter>(
    emitter: &mut E, again: &str, done: &str, tail: Option<(usize, usize)>,
) {
    use crate::values::packed_slots::{emit_publish_length, emit_store_indexed_word};
    let arm = emitter.arch() == Arch::AArch64;
    let (fiber, index, count, array, source, scratch) = match (arm, tail.is_some()) {
        (true, false) => ("x19", "x23", "x21", "x22", "x23", "x10"),
        (true, true) => ("x19", "x23", "x22", "x12", "x9", "x11"),
        (false, false) => ("r12", "rbx", "r14", "r15", "rbx", "r10"),
        (false, true) => ("r12", "rbx", "r15", "r10", "r10", "r11"),
    };
    let load_array = |e: &mut E| {
        if let Some((_, slot)) = tail {
            if arm {
                e.emit_load_temporary_stack_slot(array, slot);
            } else {
                e.load_at_offset(array, slot);
            }
        }
    };
    emitter.instruction(if arm { "mov x23, #0" } else { "xor ebx, ebx" });      // start with an empty destination
    emitter.label(again);
    emitter.instruction(&format!("cmp {index}, {count}"));                      // compare with the visible argument count
    emitter.instruction(&format!("{} {done}", if arm { "b.hs" } else { "jae" }));// stop at the end of the vector
    if let Some((skip, _)) = tail {
        if arm {
            emitter.instruction(&format!("add x9, x23, #{skip}"));              // skip the fixed parameters
        } else {
            emitter.instruction("mov r10, rbx");                                // start with the destination index
            if skip != 0 {
                emitter.instruction(&format!("add r10, {skip}"));               // skip the fixed parameters
            }
        }
    }
    let result = emitter.int_result_reg();
    crate::coroutine_storage::emit_load_indexed_start_argument(emitter, result, fiber, source, scratch);
    emitter.emit_call_label("__rt_incref");
    load_array(emitter);
    emit_store_indexed_word(emitter, array, index, result, if arm { "x11" } else { "r11" });
    emitter.instruction(if arm { "add x23, x23, #1" } else { "add rbx, 1" });   // advance the destination index
    emitter.instruction(&format!("{} {again}", if arm { "b" } else { "jmp" })); // retain the next cell
    emitter.label(done);
    load_array(emitter);
    emit_publish_length(emitter, array, count);
}
