//! Purpose:
//! Allocates the reference cells `unserialize()` shares and checks decoded objects' classes.
//!
//! Called from:
//! - `reference_slot` and `rebind_key`, when they create or bind a shared cell.
//!
//! Key details:
//! - Shared cells have the typed-property layout with no declared type (acceptance code zero).
//! - A property binding to one records itself through `__rt_reference_source_transfer`, so every
//!   later write through any alias is checked.
//! - The value the cell already holds was checked by the property storage before it binds.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits the class check the property storage runs on a decoded object.
///
/// AArch64 takes the value box in x15 and the row word in x12 and answers in x4; x86_64 takes
/// r9 and the row at r10, and answers in r8. Every other register the storage reads survives.
fn emit_check_class(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_unser_check_class");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #112");                            // preserved registers and frame record
            emitter.instruction("stp x29, x30, [sp, #96]");                     // save the frame pointer and return address
            emitter.instruction("add x29, sp, #96");                            // establish the frame
            emitter.instruction("stp x0, x1, [sp]");                            // preserve the object and key
            emitter.instruction("stp x2, x3, [sp, #16]");                       // preserve the key length and value
            emitter.instruction("stp x9, x10, [sp, #32]");                      // preserve the class id and row
            emitter.instruction("stp x11, x12, [sp, #48]");                     // preserve the tag and row word
            emitter.instruction("stp x13, x14, [sp, #64]");                     // preserve the row index and pointer
            emitter.instruction("str x15, [sp, #80]");                          // preserve the checked box
            emitter.instruction("mov x4, #1");                                  // accept unless a class is required
            emitter.instruction("lsr x1, x12, #2");                             // required id, plus one
            emitter.instruction("cbz x1, __rt_unser_check_class_done");         // no class is named
            emitter.instruction("ldr x9, [x15]");                               // runtime tag of the value
            emitter.instruction("cmp x9, #6");                                  // is it an object?
            emitter.instruction("b.ne __rt_unser_check_class_done");            // the tag mask judged other values
            emitter.instruction("sub x1, x1, #1");                              // class or interface id
            emitter.instruction("and x2, x12, #2");                             // interface target flag
            emitter.instruction("lsr x2, x2, #1");                              // as a boolean
            emitter.instruction("mov x0, x15");                                 // the boxed object
            emitter.instruction("bl __rt_mixed_instanceof");                    // is it an instance?
            emitter.instruction("mov x4, x0");                                  // report the answer
            emitter.label("__rt_unser_check_class_done");
            emitter.instruction("ldp x0, x1, [sp]");                            // restore the object and key
            emitter.instruction("ldp x2, x3, [sp, #16]");                       // restore the key length and value
            emitter.instruction("ldp x9, x10, [sp, #32]");                      // restore the class id and row
            emitter.instruction("ldp x11, x12, [sp, #48]");                     // restore the tag and row word
            emitter.instruction("ldp x13, x14, [sp, #64]");                     // restore the row index and pointer
            emitter.instruction("ldr x15, [sp, #80]");                          // restore the checked box
            emitter.instruction("ldp x29, x30, [sp, #96]");                     // restore the frame pointer and return address
            emitter.instruction("add sp, sp, #112");                            // release the frame
            emitter.instruction("ret");                                         // return x4
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the frame
            emitter.instruction("sub rsp, 32");                                 // preserved registers
            emitter.instruction("mov QWORD PTR [rbp - 8], rax");                // preserve the tag
            emitter.instruction("mov QWORD PTR [rbp - 16], r9");                // preserve the value box
            emitter.instruction("mov QWORD PTR [rbp - 24], r10");               // preserve the diagnostic row
            emitter.instruction("mov r8, 1");                                   // accept unless a class is required
            emitter.instruction("mov rsi, QWORD PTR [r10 + 24]");               // row word
            emitter.instruction("mov rdx, rsi");                                // keep the interface flag
            emitter.instruction("shr rsi, 2");                                  // required id, plus one
            emitter.instruction("jz __rt_unser_check_class_done");              // no class is named
            emitter.instruction("cmp QWORD PTR [r9], 6");                       // is the value an object?
            emitter.instruction("jne __rt_unser_check_class_done");             // the tag mask judged other values
            emitter.instruction("sub rsi, 1");                                  // class or interface id
            emitter.instruction("shr rdx, 1");                                  // move the interface flag down
            emitter.instruction("and rdx, 1");                                  // as a boolean
            emitter.instruction("mov rdi, r9");                                 // the boxed object
            emitter.instruction("call __rt_mixed_instanceof");                  // is it an instance?
            emitter.instruction("mov r8, rax");                                 // report the answer
            emitter.label("__rt_unser_check_class_done");
            emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                // restore the tag
            emitter.instruction("mov r9, QWORD PTR [rbp - 16]");                // restore the value box
            emitter.instruction("mov r10, QWORD PTR [rbp - 24]");               // restore the diagnostic row
            emitter.instruction("leave");                                       // release the frame
            emitter.instruction("ret");                                         // return r8
        }
    }
}

/// Emits `__rt_unser_cell_new()` and the class check the property storage runs.
pub(super) fn emit(emitter: &mut Emitter) {
    emit_check_class(emitter);
    let target = emitter.target;
    emitter.blank();
    emitter.label_global("__rt_unser_cell_new");
    abi::emit_frame_prologue(emitter, 32);
    abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, 0), 7);
    for index in 1..5 {
        abi::emit_load_int_immediate(emitter, abi::int_arg_reg_name(target, index), 0);
    }
    abi::emit_call_label(emitter, "__rt_property_reference_cell_new");
    abi::emit_frame_restore(emitter, 32);
    abi::emit_return(emitter);
}
