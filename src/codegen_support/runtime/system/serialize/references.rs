//! Purpose:
//! Emits the part of `serialize()` that recognizes array entries bound by reference.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::serialize`, from the hash entry walk and from
//!   both declared-property writers (every property, and `__sleep()` names).
//!
//! Key details:
//! - An entry in a PHP reference set stores tag 11 and a managed cell. The cell address is the
//!   identity: the first visit records it, a later one is written as `R:<index>;` and takes no
//!   index. This also ends the walk of an array that contains itself.
//! - PHP identifies a reference to an object by the object, so both kinds share one map.
//! - A cell with a single owner is not a PHP reference: a by-reference `foreach` leaves such
//!   cells, and a declared property can sit in one only because the compiler promoted it. Only
//!   one holding an array enters the map, and only while that array is being written.

use crate::codegen_support::abi;
use crate::codegen_support::sentinels::{
    SERPROP_MIXED_REFERENCE_PROPERTY_FLAG, SERPROP_REFERENCE_PROPERTY_FLAG,
};
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::reference_cells::emit_branch_if_symbol_cell;

/// Emits `__rt_serialize_ref`: writes `R:<index>;` when the reference was already serialized.
///
/// Takes the reference cell in the integer result register and returns 1 there when the
/// entry is written (a back-reference, or an array only this cell's entry owns), 0 when the caller
/// must serialize the value the cell holds.
pub(super) fn emit_serialize_ref(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: serialize_ref (PHP reference back-reference) ---");
    emitter.label_global("__rt_serialize_ref");
    if emitter.target.arch == Arch::AArch64 {
        emit_serialize_ref_aarch64(emitter);
    } else {
        emit_serialize_ref_x86_64(emitter);
    }
}

/// AArch64 body of `__rt_serialize_ref`. Frame: [16] cell, [24] identity, [32] object flag,
/// [40] array only one entry owns, [48] index of the first occurrence.
fn emit_serialize_ref_aarch64(emitter: &mut Emitter) {
    emitter.instruction("stp x29, x30, [sp, #-64]!");                           // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the reference frame
    emitter.instruction("str x0, [sp, #16]");                                   // keep the reference cell
    // -- find the identity: the object behind the reference, or the cell itself --
    emitter.instruction("mov x12, x0");                                         // the cell is the identity
    emitter.instruction("mov x13, #0");                                         // not an object so far
    emitter.instruction("mov x10, #8");                                         // a cell without a box holds null
    emitter.instruction("ldr x9, [x0]");                                        // boxed value the cell owns
    emitter.label("__rt_serialize_ref_unwrap");
    emitter.instruction("cbz x9, __rt_serialize_ref_identity");                 // no box to look into
    emitter.instruction("ldr x10, [x9]");                                       // boxed value tag
    emitter.instruction("cmp x10, #7");                                         // a nested box?
    emitter.instruction("b.ne __rt_serialize_ref_unwrapped");                   // no: this is the value
    emitter.instruction("ldr x11, [x9, #16]");                                  // persistent reference marker
    emitter.instruction("cmp x11, #1");                                         // a wrapper that several cells may share?
    emitter.instruction("b.ne __rt_serialize_ref_inner");                       // no: an ordinary nested box
    emitter.instruction("mov x12, x9");                                         // the wrapper names the reference set
    emitter.label("__rt_serialize_ref_inner");
    emitter.instruction("ldr x9, [x9, #8]");                                    // inner box
    emitter.instruction("b __rt_serialize_ref_unwrap");                         // look inside it
    emitter.label("__rt_serialize_ref_unwrapped");
    emitter.instruction("cmp x10, #6");                                         // an object?
    emitter.instruction("b.ne __rt_serialize_ref_identity");                    // no: keep the cell
    emitter.instruction("ldr x12, [x9, #8]");                                   // the object is the identity
    emitter.instruction("mov x13, #1");                                         // the object path records it
    emitter.label("__rt_serialize_ref_identity");
    emitter.instruction("stp x12, x13, [sp, #24]");                             // keep the identity and the object flag
    // -- PHP treats a cell with a single owner as a plain value; only an array can lead back.
    //    A global or static symbol has no owner count and is always a reference --
    emitter.instruction("str xzr, [sp, #40]");                                  // a shared reference until proven otherwise
    emitter.instruction("ldr x9, [sp, #16]");                                   // reference cell
    emitter.instruction("cbnz x13, __rt_serialize_ref_owned");                  // an object is its own identity: count the cell's owners
    emitter.instruction("cmp x12, x9");                                         // did a shared wrapper replace the identity?
    emitter.instruction("b.ne __rt_serialize_ref_lookup");                      // yes: a PHP reference whatever the cell's owners
    emitter.label("__rt_serialize_ref_owned");
    emit_branch_if_symbol_cell(emitter, "x9", ["x11", "x14"], "__rt_serialize_ref_lookup");
    emitter.instruction("ldr w9, [x9, #-12]");                                  // owners of the cell
    emitter.instruction("cmp w9, #2");                                          // does anything else share it?
    emitter.instruction("b.hs __rt_serialize_ref_lookup");                      // yes: a PHP reference
    emitter.instruction("sub x10, x10, #4");                                    // indexed arrays and hashes are tags 4 and 5
    emitter.instruction("cmp x10, #1");                                         // is the value an array?
    emitter.instruction("b.hi __rt_serialize_ref_unseen");                      // any other plain value takes no map entry
    emitter.instruction("mov x9, #1");                                          // an array only one entry owns
    emitter.instruction("str x9, [sp, #40]");                                   // track it while it is written
    emitter.label("__rt_serialize_ref_lookup");
    emitter.instruction("ldr x0, [sp, #24]");                                   // identity
    emitter.instruction("bl __rt_ser_map_get");                                 // x0 = index of the first occurrence, or 0
    emitter.instruction("cbnz x0, __rt_serialize_ref_found");                   // already serialized
    emitter.instruction("ldr x9, [sp, #32]");                                   // object flag
    emitter.instruction("cbnz x9, __rt_serialize_ref_unseen");                  // the object path records its own identity
    // -- first visit: the value takes the next index --
    abi::emit_load_symbol_to_reg(emitter, "x1", "_ser_value_counter", 0);
    emitter.instruction("add x1, x1, #1");                                      // index the value is about to take
    emitter.instruction("ldr x0, [sp, #24]");                                   // identity
    emitter.instruction("bl __rt_ser_map_put");                                 // record the reference cell
    emitter.instruction("ldr x9, [sp, #40]");                                   // is this an array only one entry owns?
    emitter.instruction("cbz x9, __rt_serialize_ref_unseen");                   // no: the caller writes the value
    // -- written in full each time it is met, and recorded only meanwhile, so it ends --
    emitter.instruction("ldr x9, [sp, #16]");                                   // reference cell
    emitter.instruction("ldr x1, [x9]");                                        // boxed value the cell owns
    emitter.instruction("mov x0, #7");                                          // it is a boxed Mixed
    emitter.instruction("mov x2, #0");                                          // a box has no high payload word
    emitter.instruction("bl __rt_serialize_value");                             // append the array
    emitter.instruction("ldr x0, [sp, #24]");                                   // identity
    emitter.instruction("bl __rt_ser_map_remove");                              // forget the cell and free its slot
    emitter.instruction("b __rt_serialize_ref_written");                        // the array was written here
    emitter.label("__rt_serialize_ref_unseen");
    emitter.instruction("mov x0, #0");                                          // the caller serializes the referenced value
    emitter.instruction("b __rt_serialize_ref_return");                         // leave
    emitter.label("__rt_serialize_ref_found");
    emitter.instruction("str x0, [sp, #48]");                                   // keep the index across the literal
    super::emit_append_literal_aarch64(emitter, b"R:", "the reference prefix");
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload the index
    emitter.instruction("bl __rt_serialize_uint");                              // append the index digits
    super::emit_append_literal_aarch64(emitter, b";", "the reference terminator");
    emitter.label("__rt_serialize_ref_written");
    emitter.instruction("mov x0, #1");                                          // nothing is left to serialize for this entry
    emitter.label("__rt_serialize_ref_return");
    emitter.instruction("ldp x29, x30, [sp], #64");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // return whether the entry is written
}

/// x86_64 body of `__rt_serialize_ref`. Frame: [rbp-8] cell, [rbp-16] identity, [rbp-24] object
/// flag, [rbp-32] array only one entry owns, [rbp-40] index of the first occurrence.
fn emit_serialize_ref_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the reference frame
    emitter.instruction("sub rsp, 48");                                         // reference state
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the reference cell
    // -- find the identity: the object behind the reference, or the cell itself --
    emitter.instruction("mov rdx, rax");                                        // the cell is the identity
    emitter.instruction("xor r8d, r8d");                                        // not an object so far
    emitter.instruction("mov r10, 8");                                          // a cell without a box holds null
    emitter.instruction("mov r9, QWORD PTR [rax]");                             // boxed value the cell owns
    emitter.label("__rt_serialize_ref_unwrap");
    emitter.instruction("test r9, r9");                                         // is there a box?
    emitter.instruction("jz __rt_serialize_ref_identity");                      // no box to look into
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // boxed value tag
    emitter.instruction("cmp r10, 7");                                          // a nested box?
    emitter.instruction("jne __rt_serialize_ref_unwrapped");                    // no: this is the value
    emitter.instruction("cmp QWORD PTR [r9 + 16], 1");                          // a wrapper that several cells may share?
    emitter.instruction("jne __rt_serialize_ref_inner_x");                      // no: an ordinary nested box
    emitter.instruction("mov rdx, r9");                                         // the wrapper names the reference set
    emitter.label("__rt_serialize_ref_inner_x");
    emitter.instruction("mov r9, QWORD PTR [r9 + 8]");                          // inner box
    emitter.instruction("jmp __rt_serialize_ref_unwrap");                       // look inside it
    emitter.label("__rt_serialize_ref_unwrapped");
    emitter.instruction("cmp r10, 6");                                          // an object?
    emitter.instruction("jne __rt_serialize_ref_identity");                     // no: keep the cell
    emitter.instruction("mov rdx, QWORD PTR [r9 + 8]");                         // the object is the identity
    emitter.instruction("mov r8d, 1");                                          // the object path records it
    emitter.label("__rt_serialize_ref_identity");
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the identity
    emitter.instruction("mov QWORD PTR [rbp - 24], r8");                        // keep the object flag
    // -- PHP treats a cell with a single owner as a plain value; only an array can lead back.
    //    A global or static symbol has no owner count and is always a reference --
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // a shared reference until proven otherwise
    emitter.instruction("test r8d, r8d");                                       // an object is its own identity
    emitter.instruction("jnz __rt_serialize_ref_owned_x");                      // count the cell's owners
    emitter.instruction("cmp rdx, rax");                                        // did a shared wrapper replace the identity?
    emitter.instruction("jne __rt_serialize_ref_lookup");                       // yes: a PHP reference whatever the cell's owners
    emitter.label("__rt_serialize_ref_owned_x");
    emit_branch_if_symbol_cell(emitter, "rax", ["r9", "r11"], "__rt_serialize_ref_lookup");
    emitter.instruction("cmp DWORD PTR [rax - 12], 2");                         // does anything else share the cell?
    emitter.instruction("jae __rt_serialize_ref_lookup");                       // yes: a PHP reference
    emitter.instruction("sub r10, 4");                                          // indexed arrays and hashes are tags 4 and 5
    emitter.instruction("cmp r10, 1");                                          // is the value an array?
    emitter.instruction("ja __rt_serialize_ref_unseen");                        // any other plain value takes no map entry
    emitter.instruction("mov QWORD PTR [rbp - 32], 1");                         // an array only one entry owns
    emitter.label("__rt_serialize_ref_lookup");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // identity
    emitter.instruction("call __rt_ser_map_get");                               // rax = index of the first occurrence, or 0
    emitter.instruction("test rax, rax");                                       // already serialized?
    emitter.instruction("jnz __rt_serialize_ref_found");                        // write the back-reference
    emitter.instruction("cmp QWORD PTR [rbp - 24], 0");                         // does the reference lead to an object?
    emitter.instruction("jne __rt_serialize_ref_unseen");                       // the object path records its own identity
    // -- first visit: the value takes the next index --
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_ser_value_counter", 0);
    emitter.instruction("add rsi, 1");                                          // index the value is about to take
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // identity
    emitter.instruction("call __rt_ser_map_put");                               // record the reference cell
    emitter.instruction("cmp QWORD PTR [rbp - 32], 0");                         // is this an array only one entry owns?
    emitter.instruction("je __rt_serialize_ref_unseen");                        // no: the caller writes the value
    // -- written in full each time it is met, and recorded only meanwhile, so it ends --
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reference cell
    emitter.instruction("mov rsi, QWORD PTR [rax]");                            // boxed value the cell owns
    emitter.instruction("mov rdi, 7");                                          // it is a boxed Mixed
    emitter.instruction("xor edx, edx");                                        // a box has no high payload word
    emitter.instruction("call __rt_serialize_value");                           // append the array
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // identity
    emitter.instruction("call __rt_ser_map_remove");                            // forget the cell and free its slot
    emitter.instruction("jmp __rt_serialize_ref_written");                      // the array was written here
    emitter.label("__rt_serialize_ref_unseen");
    emitter.instruction("xor eax, eax");                                        // the caller serializes the referenced value
    emitter.instruction("jmp __rt_serialize_ref_return");                       // leave
    emitter.label("__rt_serialize_ref_found");
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep the index across the literal
    super::emit_append_literal_x86_64(emitter, b"R:", "the reference prefix");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the index
    emitter.instruction("call __rt_serialize_uint");                            // append the index digits
    super::emit_append_literal_x86_64(emitter, b";", "the reference terminator");
    emitter.label("__rt_serialize_ref_written");
    emitter.instruction("mov eax, 1");                                          // nothing is left to serialize for this entry
    emitter.label("__rt_serialize_ref_return");
    emitter.instruction("leave");                                               // drop the reference frame
    emitter.instruction("ret");                                                 // return whether the entry is written
}

/// Emits `__rt_serialize_prop_ref`: `__rt_serialize_ref` for one declared property.
///
/// Takes the object and the property's descriptor row (x0, x1 / rdi, rsi) and returns 1 when
/// the back-reference was written in place of the value, 0 when the caller must write it.
pub(super) fn emit_serialize_prop_ref(emitter: &mut Emitter) {
    let flags = SERPROP_REFERENCE_PROPERTY_FLAG | SERPROP_MIXED_REFERENCE_PROPERTY_FLAG;
    emitter.blank();
    emitter.comment("--- runtime: serialize_prop_ref (declared property bound by reference) ---");
    emitter.label_global("__rt_serialize_prop_ref");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("ldr x9, [x1, #24]");                               // logical tag and storage flags of the row
        emitter.instruction(&format!("mov x10, #{flags}"));                     // an unconstrained Mixed cell
        emitter.instruction("and x9, x9, x10");                                 // keep the two storage flags
        emitter.instruction("cmp x9, x10");                                     // is the slot such a cell?
        emitter.instruction("b.ne __rt_serialize_prop_ref_value");              // other slots hold their value
        emitter.instruction("ldr x9, [x1, #16]");                               // property byte offset
        emitter.instruction("ldr x0, [x0, x9]");                                // the cell the property is bound to
        emitter.instruction("b __rt_serialize_ref");                            // the same identity map as array entries
        emitter.label("__rt_serialize_prop_ref_value");
        emitter.instruction("mov x0, #0");                                      // the caller writes the value
    } else {
        emitter.instruction("mov r9, QWORD PTR [rsi + 24]");                    // logical tag and storage flags of the row
        emitter.instruction(&format!("and r9, {flags}"));                       // keep the two storage flags
        emitter.instruction(&format!("cmp r9, {flags}"));                       // is the slot an unconstrained Mixed cell?
        emitter.instruction("jne __rt_serialize_prop_ref_value");               // other slots hold their value
        emitter.instruction("mov r9, QWORD PTR [rsi + 16]");                    // property byte offset
        emitter.instruction("mov rax, QWORD PTR [rdi + r9]");                   // the cell the property is bound to
        emitter.instruction("jmp __rt_serialize_ref");                          // the same identity map as array entries
        emitter.label("__rt_serialize_prop_ref_value");
        emitter.instruction("xor eax, eax");                                    // the caller writes the value
    }
    emitter.instruction("ret");                                                 // return the back-reference flag
}
