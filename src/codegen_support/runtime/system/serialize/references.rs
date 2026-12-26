//! Purpose:
//! Emits the part of `serialize()` that recognizes array entries bound by reference.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::serialize`, from the hash entry walk.
//!
//! Key details:
//! - An entry in a PHP reference set stores tag 11 and a managed cell. The cell address is the
//!   identity: the first visit records it, a later one is written as `R:<index>;` and takes no
//!   index. This also ends the walk of an array that contains itself.
//! - PHP identifies a reference to an object by the object, so both kinds share one map.

use super::emit_serialize_ins as ins;
use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_serialize_ref`: writes `R:<index>;` when the reference was already serialized.
///
/// Takes the reference cell in the integer result register and returns 1 there when the
/// back-reference was written, 0 when the caller must serialize the value the cell holds.
pub(super) fn emit_serialize_ref(emitter: &mut Emitter) {
    let arm = emitter.target.arch == Arch::AArch64;
    let pick = |a: &'static str, x: &'static str| if arm { a } else { x };
    let count = pick("x9", "r9");
    let table = pick("x11", "r11");
    let scratch = pick("x10", "r10");
    emitter.blank();
    emitter.comment("--- runtime: serialize_ref (PHP reference back-reference) ---");
    emitter.label_global("__rt_serialize_ref");
    // -- find the identity: the object behind the reference, or the cell itself --
    ins(emitter, "mov x12, x0", "mov rdx, rax");
    ins(emitter, "mov x13, #0", "xor r8d, r8d");
    ins(emitter, "ldr x9, [x0]", "mov r9, QWORD PTR [rax]");
    emitter.label("__rt_serialize_ref_unwrap");
    if arm {
        emitter.instruction("cbz x9, __rt_serialize_ref_identity");             // a cell without a box holds null
    } else {
        emitter.instruction("test r9, r9");                                     // does the cell hold a box?
        emitter.instruction("jz __rt_serialize_ref_identity");                  // a cell without a box holds null
    }
    ins(emitter, "ldr x10, [x9]", "mov r10, QWORD PTR [r9]");
    ins(emitter, "cmp x10, #7", "cmp r10, 7");
    ins(emitter, "b.ne __rt_serialize_ref_unwrapped", "jne __rt_serialize_ref_unwrapped");
    ins(emitter, "ldr x9, [x9, #8]", "mov r9, QWORD PTR [r9 + 8]");
    ins(emitter, "b __rt_serialize_ref_unwrap", "jmp __rt_serialize_ref_unwrap");
    emitter.label("__rt_serialize_ref_unwrapped");
    ins(emitter, "cmp x10, #6", "cmp r10, 6");
    ins(emitter, "b.ne __rt_serialize_ref_identity", "jne __rt_serialize_ref_identity");
    ins(emitter, "ldr x12, [x9, #8]", "mov rdx, QWORD PTR [r9 + 8]");
    ins(emitter, "mov x13, #1", "mov r8d, 1");
    emitter.label("__rt_serialize_ref_identity");
    // -- look the identity up among everything already serialized --
    abi::emit_symbol_address(emitter, count, "_ser_obj_count");
    ins(emitter, "ldr x9, [x9]", "mov r9, QWORD PTR [r9]");
    abi::emit_symbol_address(emitter, table, "_ser_obj_ptrs");
    abi::emit_load_int_immediate(emitter, scratch, 0);
    emitter.label("__rt_serialize_ref_scan");
    ins(emitter, "cmp x10, x9", "cmp r10, r9");
    ins(emitter, "b.ge __rt_serialize_ref_new", "jge __rt_serialize_ref_new");
    if arm {
        emitter.instruction("ldr x14, [x11, x10, lsl #3]");                     // recorded identity
        emitter.instruction("cmp x14, x12");                                    // is it this reference?
    } else {
        emitter.instruction("cmp QWORD PTR [r11 + r10 * 8], rdx");              // is it this reference?
    }
    ins(emitter, "b.eq __rt_serialize_ref_found", "je __rt_serialize_ref_found");
    ins(emitter, "add x10, x10, #1", "add r10, 1");
    ins(emitter, "b __rt_serialize_ref_scan", "jmp __rt_serialize_ref_scan");
    emitter.label("__rt_serialize_ref_new");
    // -- first visit: an object records itself, any other value takes the next index --
    if arm {
        emitter.instruction("cbnz x13, __rt_serialize_ref_unseen");             // the object path records its own identity
        emitter.instruction("mov x14, #65536");                                 // identity map capacity
        emitter.instruction("cmp x9, x14");                                     // is the map full?
        emitter.instruction("b.ge __rt_serialize_ref_unseen");                  // full: write the value without recording it
        emitter.instruction("str x12, [x11, x9, lsl #3]");                      // record the reference cell
    } else {
        emitter.instruction("test r8, r8");                                     // does the reference lead to an object?
        emitter.instruction("jnz __rt_serialize_ref_unseen");                   // the object path records its own identity
        emitter.instruction("cmp r9, 65536");                                   // is the identity map full?
        emitter.instruction("jge __rt_serialize_ref_unseen");                   // full: write the value without recording it
        emitter.instruction("mov QWORD PTR [r11 + r9 * 8], rdx");               // record the reference cell
    }
    abi::emit_symbol_address(emitter, scratch, "_ser_value_counter");
    ins(emitter, "ldr x10, [x10]", "mov r10, QWORD PTR [r10]");
    ins(emitter, "add x10, x10, #1", "add r10, 1");
    abi::emit_symbol_address(emitter, table, "_ser_obj_idxs");
    ins(emitter, "str x10, [x11, x9, lsl #3]", "mov QWORD PTR [r11 + r9 * 8], r10");
    ins(emitter, "add x9, x9, #1", "add r9, 1");
    abi::emit_symbol_address(emitter, table, "_ser_obj_count");
    ins(emitter, "str x9, [x11]", "mov QWORD PTR [r11], r9");
    emitter.label("__rt_serialize_ref_unseen");
    abi::emit_load_int_immediate(emitter, abi::int_result_reg(emitter), 0);
    emitter.instruction("ret");                                                 // the caller serializes the referenced value
    emitter.label("__rt_serialize_ref_found");
    abi::emit_symbol_address(emitter, table, "_ser_obj_idxs");
    if arm {
        emitter.instruction("ldr x0, [x11, x10, lsl #3]");                      // index of the first occurrence
        emitter.instruction("stp x29, x30, [sp, #-32]!");                       // save frame pointer and return address
        emitter.instruction("mov x29, sp");                                     // establish the back-reference frame
        emitter.instruction("str x0, [sp, #16]");                               // keep the index across the literal
        super::emit_append_literal_aarch64(emitter, b"R:", "the reference prefix");
        emitter.instruction("ldr x0, [sp, #16]");                               // reload the index
        emitter.instruction("bl __rt_serialize_uint");                          // append the index digits
        super::emit_append_literal_aarch64(emitter, b";", "the reference terminator");
        emitter.instruction("mov x0, #1");                                      // report the back-reference
        emitter.instruction("ldp x29, x30, [sp], #32");                         // restore frame pointer and return address
    } else {
        emitter.instruction("push rbp");                                        // save the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the back-reference frame
        emitter.instruction("sub rsp, 16");                                     // room for the index
        emitter.instruction("mov rax, QWORD PTR [r11 + r10 * 8]");              // index of the first occurrence
        emitter.instruction("mov QWORD PTR [rbp - 8], rax");                    // keep it across the literal
        super::emit_append_literal_x86_64(emitter, b"R:", "the reference prefix");
        emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                    // reload the index
        emitter.instruction("call __rt_serialize_uint");                        // append the index digits
        super::emit_append_literal_x86_64(emitter, b";", "the reference terminator");
        emitter.instruction("mov eax, 1");                                      // report the back-reference
        emitter.instruction("leave");                                           // drop the back-reference frame
    }
    emitter.instruction("ret");                                                 // nothing is left to serialize for this entry
}
