//! Purpose:
//! Projects a scalar result from temporary owned values and retires the source owner.
//!
//! Called from:
//! - Compiler fast paths that read a length, count, or unboxed scalar from a runtime result.
//!
//! Key details:
//! - The scalar projection survives cleanup even if cleanup clobbers the result registers.
//! - Callers supply any PHP type-error emission.

use crate::{Arch, Emitter};

/// Computes a scalar from an unboxed temporary and retires it using the caller's frame slots.
pub fn emit_project_box_in_runtime_frame<E: Emitter>(
    emitter: &mut E,
    owner_slot: usize,
    scalar_slot: usize,
    project: impl FnOnce(&mut E) -> &'static str,
) {
    use crate::{cleanup::NativeOwnerRelease, frame_owners};

    let result = emitter.int_result_reg();
    frame_owners::emit_store_runtime_slot(emitter, result, owner_slot);
    emitter.emit_call_label("__rt_mixed_unbox");
    let scalar = project(emitter);
    frame_owners::emit_store_runtime_slot(emitter, scalar, scalar_slot);
    frame_owners::emit_retire_runtime_slot(emitter, owner_slot, NativeOwnerRelease::Boxed);
    frame_owners::emit_load_runtime_slot(emitter, result, scalar_slot);
}

/// Releases a native string pair after moving its length into the integer result register.
pub fn emit_string_length_and_release(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #32");                             // reserve the string pair across the release
            emitter.instruction("stp x1, x2, [sp, #0]");                        // save the produced string pointer and length
            emitter.instruction("mov x0, x1");                                  // pass the produced string to the uniform release
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("ldr x0, [sp, #8]");                            // return the measured string length
            emitter.instruction("add sp, sp, #32");                             // release the measurement frame
        }
        Arch::X86_64 => {
            emitter.instruction("sub rsp, 32");                                 // reserve the string length across the release
            emitter.instruction("mov QWORD PTR [rsp], rdx");                    // save the produced string length
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("mov rax, QWORD PTR [rsp]");                    // return the measured string length
            emitter.instruction("add rsp, 32");                                 // release the measurement frame
        }
    }
}

/// Counts an owned array result or releases false before raising PHP count's TypeError.
pub fn emit_boxed_array_length_and_release<E: Emitter, S>(
    state: &mut S,
    host_emitter: fn(&mut S) -> &mut E,
    countable: &str,
    type_error: impl FnOnce(&mut S),
) {
    let emitter = host_emitter(state);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #32");                             // reserve the cell and its count
            emitter.instruction("str x0, [sp, #0]");                            // save the boxed array-or-false result
            emitter.emit_call_label("__rt_mixed_unbox");
            crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::INDEXED_ARRAY); // is the split result an array container?
            emitter.instruction(&format!("b.eq {countable}"));                  // array results proceed to the count
            crate::emit_compare_value_tag(emitter, "x0", crate::ValueTag::ASSOC_ARRAY); // is the split result an array container?
            emitter.instruction(&format!("b.eq {countable}"));                  // array results proceed to the count
            emitter.instruction("ldr x0, [sp, #0]");                            // release the owned false cell before throwing
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("add sp, sp, #32");                             // restore the stack before the exception path
            type_error(state);
            let emitter = host_emitter(state);
            emitter.label(countable);
            emitter.instruction("ldr x0, [sp, #0]");                            // reload the countable cell after tag inspection
            emitter.emit_call_label("__rt_mixed_count");
            emitter.instruction("str x0, [sp, #8]");                            // save the count across the cell release
            emitter.instruction("ldr x0, [sp, #0]");                            // reload the boxed cell
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("ldr x0, [sp, #8]");                            // return the count
            emitter.instruction("add sp, sp, #32");                             // release the count frame
        }
        Arch::X86_64 => {
            emitter.instruction("sub rsp, 32");                                 // reserve the cell and its count
            emitter.instruction("mov QWORD PTR [rsp], rax");                    // save the boxed array-or-false result
            emitter.emit_call_label("__rt_mixed_unbox");
            crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::INDEXED_ARRAY); // is the split result an array container?
            emitter.instruction(&format!("je {countable}"));                    // array results proceed to the count
            crate::emit_compare_value_tag(emitter, "rax", crate::ValueTag::ASSOC_ARRAY); // is the split result an array container?
            emitter.instruction(&format!("je {countable}"));                    // array results proceed to the count
            emitter.instruction("mov rax, QWORD PTR [rsp]");                    // release the owned false cell before throwing
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("add rsp, 32");                                 // restore the stack before the exception path
            type_error(state);
            let emitter = host_emitter(state);
            emitter.label(countable);
            emitter.instruction("mov rax, QWORD PTR [rsp]");                    // reload the countable cell after tag inspection
            emitter.emit_call_label("__rt_mixed_count");
            emitter.instruction("mov QWORD PTR [rsp + 8], rax");                // save the count across the cell release
            emitter.instruction("mov rax, QWORD PTR [rsp]");                    // reload the boxed cell
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                // return the count
            emitter.instruction("add rsp, 32");                                 // release the count frame
        }
    }
}

/// Unboxes a boxed `int|false` result and releases its temporary Mixed cell.
pub fn emit_unbox_boxed_int(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #32");                             // reserve the cell and payload across unboxing
            emitter.instruction("str x0, [sp, #0]");                            // save the boxed cell before unboxing
            emitter.emit_call_label("__rt_mixed_unbox");
            emitter.instruction("str x1, [sp, #8]");                            // save the integer payload before releasing the cell
            emitter.instruction("ldr x0, [sp, #0]");                            // reload the cell for its final release
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("ldr x0, [sp, #8]");                            // return the unboxed integer payload
            emitter.instruction("add sp, sp, #32");                             // release the unboxing spill slots
        }
        Arch::X86_64 => {
            emitter.instruction("sub rsp, 32");                                 // reserve the cell and payload across unboxing
            emitter.instruction("mov QWORD PTR [rsp], rax");                    // save the boxed cell before unboxing
            emitter.emit_call_label("__rt_mixed_unbox");
            emitter.instruction("mov QWORD PTR [rsp + 8], rdi");                // save the integer payload before releasing the cell
            emitter.instruction("mov rax, QWORD PTR [rsp]");                    // reload the cell for its final release
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                // return the unboxed integer payload
            emitter.instruction("add rsp, 32");                                 // release the unboxing spill slots
        }
    }
}

/// Unboxes a `string|false` cell and returns the byte length of a string, or zero for false.
pub fn emit_boxed_string_length(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #32");                             // reserve the cell, tag, and length
            emitter.instruction("str x0, [sp, #0]");                            // save the boxed cell before unboxing
            emitter.emit_call_label("__rt_mixed_unbox");
            emitter.instruction("str x0, [sp, #8]");                            // save the runtime tag
            emitter.instruction("str x2, [sp, #16]");                           // save the string byte length
            emitter.instruction("ldr x0, [sp, #0]");                            // reload the cell for its final release
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("ldr x0, [sp, #16]");                           // start with the string byte length
            emitter.instruction("ldr x9, [sp, #8]");                            // reload the runtime tag
            crate::emit_compare_value_tag(emitter, "x9", crate::ValueTag::STRING); // is this a boxed string?
            emitter.instruction("csel x0, xzr, x0, ne");                        // false and null have length zero
            emitter.instruction("add sp, sp, #32");                             // release the unboxing spill slots
        }
        Arch::X86_64 => {
            emitter.instruction("sub rsp, 32");                                 // reserve the cell, tag, and length
            emitter.instruction("mov QWORD PTR [rsp], rax");                    // save the boxed cell before unboxing
            emitter.emit_call_label("__rt_mixed_unbox");
            emitter.instruction("mov QWORD PTR [rsp + 8], rax");                // save the runtime tag
            emitter.instruction("mov QWORD PTR [rsp + 16], rdx");               // save the string byte length
            emitter.instruction("mov rax, QWORD PTR [rsp]");                    // reload the cell for its final release
            emitter.emit_call_label("__rt_decref_any");
            emitter.instruction("mov rax, QWORD PTR [rsp + 16]");               // start with the string byte length
            emitter.instruction("mov r10, QWORD PTR [rsp + 8]");                // reload the runtime tag
            crate::emit_compare_value_tag(emitter, "r10", crate::ValueTag::STRING); // is this a boxed string?
            emitter.instruction("mov r11, 0");                                  // materialize the zero length for false and null
            emitter.instruction("cmovne rax, r11");                             // false and null have length zero
            emitter.instruction("add rsp, 32");                                 // release the unboxing spill slots
        }
    }
}

/// Reads an indexed array's length header and releases the temporary array.
pub fn emit_array_length_and_release(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #32");                             // reserve the array pointer and its length
            emitter.instruction("str x0, [sp, #0]");                            // save the array before reading its length
            crate::values::packed_slots::emit_load_length(emitter, "x9", "x0"); // load the indexed-array length header
            emitter.instruction("str x9, [sp, #8]");                            // save the length across the array release
            emitter.instruction("bl __rt_decref_any");                          // release the temporary split array
            emitter.instruction("ldr x0, [sp, #8]");                            // return the array length
            emitter.instruction("add sp, sp, #32");                             // release the length spill slots
        }
        Arch::X86_64 => {
            emitter.instruction("sub rsp, 32");                                 // reserve the array pointer and its length
            emitter.instruction("mov QWORD PTR [rsp], rax");                    // save the array before reading its length
            crate::values::packed_slots::emit_load_length(emitter, "r10", "rax"); // load the indexed-array length header
            emitter.instruction("mov QWORD PTR [rsp + 8], r10");                // save the length across the array release
            emitter.instruction("call __rt_decref_any");                        // release the temporary split array
            emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                // return the array length
            emitter.instruction("add rsp, 32");                                 // release the length spill slots
        }
    }
}

/// Retains the string pointer while preserving its length in the native result pair.
pub fn emit_retain_string_result(emitter: &mut impl Emitter) {
    let (pointer, length) = emitter.string_result_regs();
    emitter.emit_push_reg_pair(pointer, length);
    emitter.emit_reg_move(emitter.int_result_reg(), pointer);
    emitter.emit_call_label("__rt_incref");
    emitter.emit_pop_reg_pair(pointer, length);
}
