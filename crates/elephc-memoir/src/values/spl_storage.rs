//! Purpose:
//! Defines the fixed native SPL object layouts and initializes their Mixed backing storage.
//!
//! Called from:
//! - The SPL constructor emitters, GC traversal and deep object reclamation.
//!
//! Key details:
//! - The compiler stages class identity, checked size and the default iteration mode.
//! - The installed backing array starts with a single owner held by the object.

use crate::{abi, Arch, Emitter, FrameOffset};

/// Offset of the list's owned Mixed array.
pub(crate) const SPL_DLL_STORAGE_OFFSET: usize = 8;
/// Offset of the list iterator index.
pub(crate) const SPL_DLL_ITER_INDEX_OFFSET: usize = 16;
/// Offset of the class-selected iteration flags.
pub(crate) const SPL_DLL_ITER_MODE_OFFSET: usize = 24;
/// Offset of the fixed array's owned Mixed array.
pub(crate) const SPL_FIXED_STORAGE_OFFSET: usize = 8;

const SPL_DLL_OBJECT_SIZE: i64 = 32;
const SPL_FIXED_OBJECT_SIZE: i64 = 16;
const SPL_DLL_INITIAL_CAPACITY: i64 = 4;

/// Selects one native field in a doubly-linked-list-family object.
#[derive(Clone, Copy)]
pub enum DllField {
    /// Owned Mixed backing array.
    Storage,
    /// Current iterator index.
    IteratorIndex,
    /// Iterator behavior flags.
    IteratorMode,
}

impl DllField {
    /// Returns the private object-field displacement.
    const fn offset(self) -> usize {
        match self {
            Self::Storage => SPL_DLL_STORAGE_OFFSET,
            Self::IteratorIndex => SPL_DLL_ITER_INDEX_OFFSET,
            Self::IteratorMode => SPL_DLL_ITER_MODE_OFFSET,
        }
    }
}

/// Loads one SPL list object field without exposing its displacement.
pub fn emit_load_dll_field(
    emitter: &mut impl Emitter,
    destination: &str,
    object: &str,
    field: DllField,
) {
    emitter.emit_load_from_address(destination, object, field.offset());
}

/// Stores one SPL list object field without exposing its displacement.
pub fn emit_store_dll_field(
    emitter: &mut impl Emitter,
    source: &str,
    object: &str,
    field: DllField,
) {
    emitter.emit_store_to_address(source, object, field.offset());
}

/// Clears one SPL list object field without exposing its displacement.
pub fn emit_clear_dll_field(emitter: &mut impl Emitter, object: &str, field: DllField) {
    emitter.emit_store_zero_to_address(object, field.offset());
}

/// Publishes empty list storage before retiring the displaced array and its cells.
pub fn emit_dll_reset_storage(emitter: &mut impl Emitter, receiver: FrameOffset) {
    let result = abi::int_result_reg(emitter);
    let (object, old) = match emitter.arch() {
        Arch::AArch64 => ("x9", "x11"),
        Arch::X86_64 => ("r9", "r11"),
    };
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(emitter, 0), SPL_DLL_INITIAL_CAPACITY);
    super::array_header::emit_allocate_mixed_slots(emitter);
    abi::load_at_offset(emitter, object, receiver.bytes());
    emit_load_dll_field(emitter, old, object, DllField::Storage);
    emit_store_dll_field(emitter, result, object, DllField::Storage);
    abi::emit_reg_move(emitter, result, old);
    emitter.emit_call_label("__rt_decref_any");
}

/// Transfers the removed cell out of the list and publishes the new cursor before release.
pub fn emit_dll_destructive_step(emitter: &mut impl Emitter, label: &str, lifo_mode: i64) {
    let lifo = format!("{label}_lifo");
    let publish_tail = format!("{label}_publish_tail");
    let retire = format!("{label}_retire");
    let receiver = abi::int_arg_reg_name(emitter, 0);
    let (object, index) = match emitter.arch() {
        Arch::AArch64 => ("x9", "x11"),
        Arch::X86_64 => ("r9", "r11"),
    };
    emitter.label(label);
    abi::emit_frame_prologue(emitter, 32);
    abi::store_at_offset(emitter, receiver, 8);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("tst x10, #{lifo_mode}"));              // check which end owns the outgoing cell
            emitter.instruction(&format!("b.ne {lifo}"));                        // remove the tail in LIFO mode
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test r10, {lifo_mode}"));              // check which end owns the outgoing cell
            emitter.instruction(&format!("jnz {lifo}"));                         // remove the tail in LIFO mode
        }
    }
    emitter.emit_call_label("__rt_spl_dll_shift");
    abi::load_at_offset(emitter, object, 8);
    emit_clear_dll_field(emitter, object, DllField::IteratorIndex);
    abi::emit_jump(emitter, &retire);
    emitter.label(&lifo);
    emitter.emit_call_label("__rt_spl_dll_pop");
    abi::load_at_offset(emitter, object, 8);
    emit_load_dll_field(emitter, index, object, DllField::Storage);
    super::packed_slots::emit_load_length(emitter, index, index);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("cbz {index}, {publish_tail}"));        // keep index zero for an empty list
            emitter.instruction(&format!("sub {index}, {index}, #1"));          // select the new last cell
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("test {index}, {index}"));              // test the new length
            emitter.instruction(&format!("jz {publish_tail}"));                  // keep index zero for an empty list
            emitter.instruction(&format!("sub {index}, 1"));                     // select the new last cell
        }
    }
    emitter.label(&publish_tail);
    emit_store_dll_field(emitter, index, object, DllField::IteratorIndex);
    emitter.label(&retire);
    emitter.emit_call_label("__rt_decref_mixed");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}

/// Loads the owned backing array from a SplFixedArray object.
pub fn emit_load_fixed_storage(
    emitter: &mut impl Emitter,
    destination: &str,
    object: &str,
) {
    emitter.emit_load_from_address(destination, object, SPL_FIXED_STORAGE_OFFSET);
}

/// Stores the owned backing array in a fresh SplFixedArray object.
pub fn emit_store_fixed_storage(
    emitter: &mut impl Emitter,
    source: &str,
    object: &str,
) {
    emitter.emit_store_to_address(source, object, SPL_FIXED_STORAGE_OFFSET);
}

/// Creates the native list with its class id and iterator mode staged in the constructor frame.
pub fn emit_dll_storage(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emit_dll_aarch64(emitter),
        Arch::X86_64 => emit_dll_x86_64(emitter),
    }
}

/// Creates the native fixed array with its class id and checked size staged in the constructor frame.
pub fn emit_fixed_storage(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => emit_fixed_aarch64(emitter),
        Arch::X86_64 => emit_fixed_x86_64(emitter),
    }
}

/// Initializes the list object and its backing on aarch64.
fn emit_dll_aarch64(emitter: &mut impl Emitter) {
    emitter.instruction(&format!("mov x0, #{}", SPL_DLL_OBJECT_SIZE));          // request the fixed SPL list object payload size
    super::object_storage::emit_allocate_object(emitter);
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the concrete SPL class id
    emitter.instruction("str x9, [x0]");                                        // store the class id at the object header
    emitter.instruction("str x0, [sp, #8]");                                    // save the object pointer while allocating storage
    emitter.instruction(&format!("mov x0, #{}", SPL_DLL_INITIAL_CAPACITY));     // initial internal storage capacity
    super::array_header::emit_allocate_mixed_slots(emitter);
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the object pointer
    emitter.instruction(&format!("str x0, [x9, #{}]", SPL_DLL_STORAGE_OFFSET)); // object.storage = internal Mixed array
    emitter.instruction(&format!("str xzr, [x9, #{}]", SPL_DLL_ITER_INDEX_OFFSET)); // iterator index starts at zero
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the class default iterator mode
    emitter.instruction(&format!("str x10, [x9, #{}]", SPL_DLL_ITER_MODE_OFFSET)); // seed the class's default mode (FIX/LIFO bits)
    emitter.instruction("mov x0, x9");                                          // return the initialized SPL object
}

/// Initializes the list object and its backing on x86_64.
fn emit_dll_x86_64(emitter: &mut impl Emitter) {
    emitter.instruction(&format!("mov rax, {}", SPL_DLL_OBJECT_SIZE));          // request fixed SPL list object payload size
    super::object_storage::emit_allocate_object(emitter);
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload concrete SPL class id
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store class id at object header
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save object pointer while allocating storage
    emitter.instruction(&format!("mov rdi, {}", SPL_DLL_INITIAL_CAPACITY));     // initial internal storage capacity
    super::array_header::emit_allocate_mixed_slots(emitter);
    emitter.instruction("mov r11, QWORD PTR [rbp - 16]");                       // reload object pointer
    emitter.instruction(&format!("mov QWORD PTR [r11 + {}], rax", SPL_DLL_STORAGE_OFFSET)); // object.storage = internal Mixed array
    emitter.instruction(&format!("mov QWORD PTR [r11 + {}], 0", SPL_DLL_ITER_INDEX_OFFSET)); // iterator index starts at zero
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the class default iterator mode
    emitter.instruction(&format!("mov QWORD PTR [r11 + {}], r10", SPL_DLL_ITER_MODE_OFFSET)); // seed the class's default mode (FIX/LIFO bits)
    emitter.instruction("mov rax, r11");                                        // return initialized SPL object
}

/// Initializes the fixed array object and its backing on aarch64.
fn emit_fixed_aarch64(emitter: &mut impl Emitter) {
    emitter.instruction(&format!("mov x0, #{}", SPL_FIXED_OBJECT_SIZE));        // request fixed-array object payload size
    super::object_storage::emit_allocate_object(emitter);
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload concrete class id
    emitter.instruction("str x9, [x0]");                                        // store class id at object header
    emitter.instruction("str x0, [sp, #16]");                                   // save object pointer while allocating storage
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload requested fixed size as array capacity
    super::array_header::emit_allocate_mixed_slots(emitter);
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload fixed size
    emitter.instruction("str x10, [x0]");                                       // logical length is the fixed size
    emitter.instruction("add x11, x0, #24");                                    // point at first storage slot
    emitter.instruction("mov x12, #0");                                         // initialize slot-zeroing cursor
    emitter.label("__rt_spl_fixed_new_zero_loop");
    emitter.instruction("cmp x12, x10");                                        // have all slots been initialized?
    emitter.instruction("b.ge __rt_spl_fixed_new_done");                        // finish once every slot is zeroed
    emitter.instruction("str xzr, [x11, x12, lsl #3]");                         // initialize slot as unset/null
    emitter.instruction("add x12, x12, #1");                                    // advance zeroing cursor
    emitter.instruction("b __rt_spl_fixed_new_zero_loop");                      // continue zeroing storage slots
    emitter.label("__rt_spl_fixed_new_done");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload object pointer
    emitter.instruction(&format!("str x0, [x9, #{}]", SPL_FIXED_STORAGE_OFFSET)); // object.storage = fixed-array storage
    emitter.instruction("mov x0, x9");                                          // return initialized SplFixedArray object
}

/// Initializes the fixed array object and its backing on x86_64.
fn emit_fixed_x86_64(emitter: &mut impl Emitter) {
    emitter.instruction(&format!("mov rax, {}", SPL_FIXED_OBJECT_SIZE));        // request fixed-array object payload size
    super::object_storage::emit_allocate_object(emitter);
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload concrete class id
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store class id at object header
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save object pointer while allocating storage
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // pass requested size as storage capacity
    super::array_header::emit_allocate_mixed_slots(emitter);
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload fixed size
    emitter.instruction("mov QWORD PTR [rax], r10");                            // logical length is fixed size
    emitter.instruction("lea r11, [rax + 24]");                                 // point at first storage slot
    emitter.instruction("xor rcx, rcx");                                        // initialize slot-zeroing cursor
    emitter.label("__rt_spl_fixed_new_zero_loop");
    emitter.instruction("cmp rcx, r10");                                        // have all slots been initialized?
    emitter.instruction("jge __rt_spl_fixed_new_done");                         // finish once every slot is zeroed
    emitter.instruction("mov QWORD PTR [r11 + rcx * 8], 0");                    // initialize slot as unset/null
    emitter.instruction("add rcx, 1");                                          // advance zeroing cursor
    emitter.instruction("jmp __rt_spl_fixed_new_zero_loop");                    // continue zeroing storage slots
    emitter.label("__rt_spl_fixed_new_done");
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // reload object pointer
    emitter.instruction(&format!("mov QWORD PTR [r11 + {}], rax", SPL_FIXED_STORAGE_OFFSET)); // object.storage = fixed-array storage
    emitter.instruction("mov rax, r11");                                        // return initialized SplFixedArray object
}

/// Loads the shared Mixed argument slot used by insertion and indexed update.
fn emit_load_dll_argument(emitter: &mut impl Emitter, destination: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.emit_load_temporary_stack_slot(destination, 16),
        Arch::X86_64 => emitter.load_at_offset(destination, 24),
    }
}

/// Retires the staged Mixed owner before reporting an invalid insertion or update.
pub fn emit_release_rejected_argument(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    emit_load_dll_argument(emitter, result);
    emitter.emit_call_label("__rt_decref_mixed");
}

/// Shifts the reserved SPL tail right, transfers the staged owner and publishes the new length.
/// The insertion frame holds the owner in its original SP- or RBP-relative slot.
pub fn emit_insert_word(emitter: &mut impl Emitter) {
    if emitter.arch() == Arch::AArch64 {
        emitter.instruction("add x11, x9, #24");                                    // point at the first storage element
        emitter.instruction("mov x13, x10");                                        // start right-shift cursor at the old length
        emitter.label("__rt_spl_dll_insert_shift_loop");
        emitter.instruction("cmp x13, x12");                                        // has the cursor reached the insertion index?
        emitter.instruction("b.le __rt_spl_dll_insert_store");                      // stop once the insertion slot is free
        emitter.instruction("sub x14, x13, #1");                                    // source index is one slot before the cursor
        emitter.instruction("ldr x15, [x11, x14, lsl #3]");                         // load the Mixed pointer being shifted right
        emitter.instruction("str x15, [x11, x13, lsl #3]");                         // store the Mixed pointer one slot to the right
        emitter.instruction("sub x13, x13, #1");                                    // move the shift cursor left
        emitter.instruction("b __rt_spl_dll_insert_shift_loop");                    // continue shifting until the insert slot is open
        emitter.label("__rt_spl_dll_insert_store");
            emit_load_dll_argument(emitter, "x14");
        emitter.instruction("str x14, [x11, x12, lsl #3]");                         // store the owned Mixed value in the insertion slot
        emitter.instruction("add x10, x10, #1");                                    // increase storage length
        emitter.instruction("str x10, [x9]");                                       // persist new storage length
    } else {
        emitter.instruction("lea r11, [r9 + 24]");                                  // point at first storage element
        emitter.instruction("mov r13, r10");                                        // start right-shift cursor at old length
        emitter.label("__rt_spl_dll_insert_shift_loop");
        emitter.instruction("cmp r13, r12");                                        // has cursor reached insertion index?
        emitter.instruction("jle __rt_spl_dll_insert_store");                       // stop once insertion slot is free
        emitter.instruction("mov r14, r13");                                        // copy destination index for source calculation
        emitter.instruction("sub r14, 1");                                          // source index is one slot before cursor
        emitter.instruction("mov r15, QWORD PTR [r11 + r14 * 8]");                  // load Mixed pointer being shifted right
        emitter.instruction("mov QWORD PTR [r11 + r13 * 8], r15");                  // store Mixed pointer one slot to the right
        emitter.instruction("sub r13, 1");                                          // move shift cursor left
        emitter.instruction("jmp __rt_spl_dll_insert_shift_loop");                  // continue shifting until insert slot opens
        emitter.label("__rt_spl_dll_insert_store");
            emit_load_dll_argument(emitter, "r14");
        emitter.instruction("mov QWORD PTR [r11 + r12 * 8], r14");                  // store owned Mixed value in insertion slot
        emitter.instruction("add r10, 1");                                          // increase storage length
        emitter.instruction("mov QWORD PTR [r9], r10");                             // persist new storage length
    }
}

/// Takes the tail owner from nonempty SPL storage in x9 or r9, with its length in x10 or r10.
pub fn emit_take_tail(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("sub x10, x10, #1");                                    // compute the last occupied index
            emitter.instruction("str x10, [x9]");                                       // shrink storage length by one
            emitter.instruction("add x11, x9, #24");                                    // point at the first storage element
            emitter.instruction("ldr x0, [x11, x10, lsl #3]");                          // return the removed Mixed cell, transferring ownership
            emitter.instruction("str xzr, [x11, x10, lsl #3]");                         // clear the stale slot beyond the new length
        }
        Arch::X86_64 => {
            emitter.instruction("sub r10, 1");                                          // compute last occupied index
            emitter.instruction("mov QWORD PTR [r9], r10");                             // shrink storage length by one
            emitter.instruction("lea r11, [r9 + 24]");                                  // point at first storage element
            emitter.instruction("mov rax, QWORD PTR [r11 + r10 * 8]");                  // return removed Mixed cell, transferring ownership
            emitter.instruction("mov QWORD PTR [r11 + r10 * 8], 0");                    // clear stale slot beyond new length
        }
    }
}

/// Takes the head owner from nonempty SPL storage in x9 or r9, with its length in x10 or r10.
pub fn emit_take_head(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("add x11, x9, #24");                                    // point at the first storage element
            emitter.instruction("ldr x0, [x11]");                                       // capture the removed first Mixed cell
            emitter.instruction("mov x12, #1");                                         // start shifting from element index 1
            emitter.label("__rt_spl_dll_shift_loop");
            emitter.instruction("cmp x12, x10");                                        // have all live elements been shifted left?
            emitter.instruction("b.ge __rt_spl_dll_shift_done");                        // finish once the cursor reaches the old length
            emitter.instruction("ldr x13, [x11, x12, lsl #3]");                         // load the next Mixed pointer
            emitter.instruction("sub x14, x12, #1");                                    // compute the destination index one slot earlier
            emitter.instruction("str x13, [x11, x14, lsl #3]");                         // move the Mixed pointer down by one slot
            emitter.instruction("add x12, x12, #1");                                    // advance the shift cursor
            emitter.instruction("b __rt_spl_dll_shift_loop");                           // continue compacting storage
            emitter.label("__rt_spl_dll_shift_done");
            emitter.instruction("sub x10, x10, #1");                                    // compute the new storage length
            emitter.instruction("str x10, [x9]");                                       // persist the shortened length
            emitter.instruction("str xzr, [x11, x10, lsl #3]");                         // clear the stale tail slot
        }
        Arch::X86_64 => {
            emitter.instruction("lea r11, [r9 + 24]");                                  // point at first storage element
            emitter.instruction("mov rax, QWORD PTR [r11]");                            // capture removed first Mixed cell
            emitter.instruction("mov r12, 1");                                          // start shifting from element index 1
            emitter.label("__rt_spl_dll_shift_loop");
            emitter.instruction("cmp r12, r10");                                        // have all live elements been shifted left?
            emitter.instruction("jge __rt_spl_dll_shift_done");                         // finish once cursor reaches old length
            emitter.instruction("mov r13, QWORD PTR [r11 + r12 * 8]");                  // load next Mixed pointer
            emitter.instruction("mov r14, r12");                                        // copy source index for destination calculation
            emitter.instruction("sub r14, 1");                                          // destination index is one slot earlier
            emitter.instruction("mov QWORD PTR [r11 + r14 * 8], r13");                  // move Mixed pointer down by one slot
            emitter.instruction("add r12, 1");                                          // advance shift cursor
            emitter.instruction("jmp __rt_spl_dll_shift_loop");                         // continue compacting storage
            emitter.label("__rt_spl_dll_shift_done");
            emitter.instruction("sub r10, 1");                                          // compute new storage length
            emitter.instruction("mov QWORD PTR [r9], r10");                             // persist shortened length
            emitter.instruction("mov QWORD PTR [r11 + r10 * 8], 0");                    // clear stale tail slot
        }
    }
}

/// Transfers the staged replacement into verified SPL storage before retiring the old value.
/// Both SPL callers stage the incoming Mixed owner in the same architecture-specific frame slot.
pub fn emit_replace_slot(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("add x12, x9, #24");                            // point at the packed payload
            emitter.instruction("ldr x0, [x12, x10, lsl #3]");                   // take the displaced Mixed owner
            emit_load_dll_argument(emitter, "x13");
            emitter.instruction("str x13, [x12, x10, lsl #3]");                  // publish the new owner before destruction
        }
        Arch::X86_64 => {
            emitter.instruction("lea r11, [r9 + 24]");                          // point at the packed payload
            emitter.instruction("mov rax, QWORD PTR [r11 + r10 * 8]");           // take the displaced Mixed owner
            emit_load_dll_argument(emitter, "r8");
            emitter.instruction("mov QWORD PTR [r11 + r10 * 8], r8");            // publish the new owner before destruction
        }
    }
    emitter.emit_call_label("__rt_decref_mixed");
}

/// Detaches the indexed list owner, compacts the survivors and clears the stale tail.
/// The old owner is released only when reentrant observers can see the new list.
pub fn emit_remove_slot(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("add x12, x9, #24");                                    // point at first storage element
            emitter.instruction("ldr x0, [x12, x10, lsl #3]");                          // load removed Mixed cell
            emitter.instruction("ldr x11, [x9]");                                       // reload old storage length
            emitter.instruction("add x13, x10, #1");                                    // start compaction after the removed slot
            emitter.label("__rt_spl_dll_offset_unset_shift_loop");
            emitter.instruction("cmp x13, x11");                                        // have all following elements shifted left?
            emitter.instruction("b.ge __rt_spl_dll_offset_unset_shrink");               // shrink once compaction is complete
            emitter.instruction("ldr x14, [x12, x13, lsl #3]");                         // load next Mixed pointer
            emitter.instruction("sub x15, x13, #1");                                    // compute destination index
            emitter.instruction("str x14, [x12, x15, lsl #3]");                         // shift Mixed pointer left by one slot
            emitter.instruction("add x13, x13, #1");                                    // advance compaction cursor
            emitter.instruction("b __rt_spl_dll_offset_unset_shift_loop");              // continue compaction
            emitter.label("__rt_spl_dll_offset_unset_shrink");
            emitter.instruction("sub x11, x11, #1");                                    // compute new length
            emitter.instruction("str x11, [x9]");                                       // persist shortened length
            emitter.instruction("str xzr, [x12, x11, lsl #3]");                         // clear stale tail slot
        }
        Arch::X86_64 => {
            emitter.instruction("lea r12, [r9 + 24]");                                  // point at first storage element
            emitter.instruction("mov rax, QWORD PTR [r12 + r10 * 8]");                  // load removed Mixed cell
            emitter.instruction("mov r11, QWORD PTR [r9]");                             // reload old storage length
            emitter.instruction("lea r13, [r10 + 1]");                                  // start compaction after removed slot
            emitter.label("__rt_spl_dll_offset_unset_shift_loop");
            emitter.instruction("cmp r13, r11");                                        // have all following elements shifted left?
            emitter.instruction("jge __rt_spl_dll_offset_unset_shrink");                // shrink once compaction is complete
            emitter.instruction("mov r14, QWORD PTR [r12 + r13 * 8]");                  // load next Mixed pointer
            emitter.instruction("mov r15, r13");                                        // copy source index for destination calculation
            emitter.instruction("sub r15, 1");                                          // compute destination index
            emitter.instruction("mov QWORD PTR [r12 + r15 * 8], r14");                  // shift Mixed pointer left by one slot
            emitter.instruction("add r13, 1");                                          // advance compaction cursor
            emitter.instruction("jmp __rt_spl_dll_offset_unset_shift_loop");            // continue compaction
            emitter.label("__rt_spl_dll_offset_unset_shrink");
            emitter.instruction("sub r11, 1");                                          // compute new length
            emitter.instruction("mov QWORD PTR [r9], r11");                             // persist shortened length
            emitter.instruction("mov QWORD PTR [r12 + r11 * 8], 0");                    // clear stale tail slot
        }
    }
    emitter.emit_call_label("__rt_decref_mixed");
}
