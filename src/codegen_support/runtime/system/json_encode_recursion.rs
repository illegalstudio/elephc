//! Purpose:
//! Emits the JSON encoder's recursion guard: an object that is already being encoded is reported
//! as `JSON_ERROR_RECURSION` instead of being walked again until the native stack overflows.
//!
//! Called from:
//! - `crate::codegen_support::runtime::system::emit_json_encode_object()`.
//!
//! Key details:
//! - `_json_active_object` heads a chain of records on the native stack. A nested
//!   `json_encode()` inside `jsonSerialize()` sees it, as PHP does.
//! - Each record is also an exception activation, so a Throwable unlinks it before the stack
//!   is reused.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_json_encode_object` (object pointer in the result register), which guards
/// `__rt_json_encode_object_body`, and the `__rt_json_recursion_unlink` leaf.
pub(crate) fn emit_json_encode_recursion(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: json_encode recursion guard ---");
    emitter.label_global("__rt_json_encode_object");
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", "_json_active_object", 0);
            emitter.label("__rt_json_recursion_walk");
            emitter.instruction("cbz x9, __rt_json_recursion_enter");           // the object is not being encoded yet
            emitter.instruction("ldr x10, [x9, #8]");                           // load the object of this active record
            emitter.instruction("cmp x10, x0");                                 // is it the object about to be encoded?
            emitter.instruction("b.eq __rt_json_recursion_found");              // encoding it again would never end
            emitter.instruction("ldr x9, [x9]");                                // follow the enclosing record
            emitter.instruction("b __rt_json_recursion_walk");                  // keep looking
            emitter.label("__rt_json_recursion_enter");
            emitter.instruction("sub sp, sp, #64");                             // hold the unwinder record, the chain record and the linkage
            emitter.instruction("stp x29, x30, [sp, #48]");                     // save frame pointer and return address
            emitter.instruction("add x29, sp, #48");                            // establish the frame
            abi::emit_load_symbol_to_reg(emitter, "x9", "_json_active_object", 0);
            emitter.instruction("stp x9, x0, [sp, #32]");                       // record the enclosing chain and this object
            emitter.instruction("add x9, sp, #32");                             // address the new chain record
            abi::emit_store_reg_to_symbol(emitter, "x9", "_json_active_object", 0);
            abi::emit_symbol_address(emitter, "x9", "__rt_json_recursion_unlink");
            emitter.instruction("str x9, [sp, #8]");                            // unlink the record if a Throwable leaves the encoding
            emitter.instruction("mov x0, sp");                                  // pass the unwinder record
            emitter.instruction("mov x1, #0");                                  // register it at the activation head
            emitter.instruction("bl __rt_exception_guard_owned");               // publish it for the unwinder
            emitter.instruction("ldr x0, [sp, #40]");                           // restore the object for the encoder
            emitter.instruction("bl __rt_json_encode_object_body");             // encode the object
            emitter.instruction("mov x0, sp");                                  // identify the completed unwinder record
            emitter.instruction("bl __rt_exception_unguard_owned");             // retire it, keeping the encoded slice registers
            emitter.instruction("mov x0, sp");                                  // identify the completed chain record
            emitter.instruction("bl __rt_json_recursion_unlink");               // the object is no longer being encoded
            emitter.instruction("ldp x29, x30, [sp, #48]");                     // restore the linkage
            emitter.instruction("add sp, sp, #64");                             // release the records
            emitter.instruction("ret");                                         // return the encoded slice
            emitter.label("__rt_json_recursion_found");
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save the linkage across the error
            emitter.instruction("mov x0, #6");                                  // JSON_ERROR_RECURSION = 6
            emitter.instruction("bl __rt_json_throw_error");                    // record the error and throw when asked to
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore the linkage
            emitter.instruction("b __rt_json_encode_null");                     // partial output shows null for the repeated object
        }
        Arch::X86_64 => {
            abi::emit_load_symbol_to_reg(emitter, "r10", "_json_active_object", 0);
            emitter.label("__rt_json_recursion_walk");
            emitter.instruction("test r10, r10");                               // is the object already being encoded?
            emitter.instruction("jz __rt_json_recursion_enter");                // no active record holds it
            emitter.instruction("cmp QWORD PTR [r10 + 8], rax");                // does this record hold the object?
            emitter.instruction("je __rt_json_recursion_found");                // encoding it again would never end
            emitter.instruction("mov r10, QWORD PTR [r10]");                    // follow the enclosing record
            emitter.instruction("jmp __rt_json_recursion_walk");                // keep looking
            emitter.label("__rt_json_recursion_enter");
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the frame
            emitter.instruction("sub rsp, 48");                                 // hold the unwinder record and the chain record
            abi::emit_load_symbol_to_reg(emitter, "r10", "_json_active_object", 0);
            emitter.instruction("mov QWORD PTR [rsp + 32], r10");               // record the enclosing chain
            emitter.instruction("mov QWORD PTR [rsp + 40], rax");               // record this object
            emitter.instruction("lea r10, [rsp + 32]");                         // address the new chain record
            abi::emit_store_reg_to_symbol(emitter, "r10", "_json_active_object", 0);
            abi::emit_symbol_address(emitter, "r10", "__rt_json_recursion_unlink");
            emitter.instruction("mov QWORD PTR [rsp + 8], r10");                // unlink the record if a Throwable leaves the encoding
            emitter.instruction("mov rdi, rsp");                                // pass the unwinder record
            emitter.instruction("xor esi, esi");                                // register it at the activation head
            emitter.instruction("call __rt_exception_guard_owned");             // publish it for the unwinder
            emitter.instruction("mov rax, QWORD PTR [rsp + 40]");               // restore the object for the encoder
            emitter.instruction("call __rt_json_encode_object_body");           // encode the object
            emitter.instruction("mov rdi, rsp");                                // identify the completed unwinder record
            emitter.instruction("call __rt_exception_unguard_owned");           // retire it, keeping the encoded slice registers
            emitter.instruction("mov rdi, rsp");                                // identify the completed chain record
            emitter.instruction("call __rt_json_recursion_unlink");             // the object is no longer being encoded
            emitter.instruction("leave");                                       // release the records
            emitter.instruction("ret");                                         // return the encoded slice
            emitter.label("__rt_json_recursion_found");
            emitter.instruction("push rbp");                                    // preserve the caller frame pointer
            emitter.instruction("mov rbp, rsp");                                // establish the frame for the error helper
            emitter.instruction("mov rax, 6");                                  // JSON_ERROR_RECURSION = 6
            emitter.instruction("call __rt_json_throw_error");                  // record the error and throw when asked to
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("jmp __rt_json_encode_null");                   // partial output shows null for the repeated object
        }
    }
    emit_recursion_unlink(emitter);
}

/// Emits `__rt_json_recursion_unlink(record)`, a leaf that removes the chain record stored 32
/// bytes into an unwinder record. It runs on normal completion and as the unwinder's callback,
/// and a suspended Fiber can leave records that are not at the head.
fn emit_recursion_unlink(emitter: &mut Emitter) {
    emitter.blank();
    emitter.label_global("__rt_json_recursion_unlink");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("add x9, x0, #32");                             // x9 = the chain record to remove
            emitter.instruction("ldr x10, [x9]");                               // x10 = its enclosing chain
            abi::emit_symbol_address(emitter, "x11", "_json_active_object");
            emitter.label("__rt_json_recursion_unlink_walk");
            emitter.instruction("ldr x12, [x11]");                              // load the record behind this link
            emitter.instruction("cbz x12, __rt_json_recursion_unlink_done");    // the record is already gone
            emitter.instruction("cmp x12, x9");                                 // does this link point at the record?
            emitter.instruction("b.eq __rt_json_recursion_unlink_found");       // splice it out
            emitter.instruction("mov x11, x12");                                // the next link is the first word of that record
            emitter.instruction("b __rt_json_recursion_unlink_walk");           // keep looking
            emitter.label("__rt_json_recursion_unlink_found");
            emitter.instruction("str x10, [x11]");                              // bypass the removed record
            emitter.label("__rt_json_recursion_unlink_done");
            emitter.instruction("ret");                                         // leave the result registers untouched
        }
        Arch::X86_64 => {
            emitter.instruction("lea r10, [rdi + 32]");                         // r10 = the chain record to remove
            emitter.instruction("mov r11, QWORD PTR [r10]");                    // r11 = its enclosing chain
            abi::emit_symbol_address(emitter, "rcx", "_json_active_object");
            emitter.label("__rt_json_recursion_unlink_walk");
            emitter.instruction("mov r8, QWORD PTR [rcx]");                     // load the record behind this link
            emitter.instruction("test r8, r8");                                 // is the record already gone?
            emitter.instruction("jz __rt_json_recursion_unlink_done");          // nothing to remove
            emitter.instruction("cmp r8, r10");                                 // does this link point at the record?
            emitter.instruction("je __rt_json_recursion_unlink_found");         // splice it out
            emitter.instruction("mov rcx, r8");                                 // the next link is the first word of that record
            emitter.instruction("jmp __rt_json_recursion_unlink_walk");         // keep looking
            emitter.label("__rt_json_recursion_unlink_found");
            emitter.instruction("mov QWORD PTR [rcx], r11");                    // bypass the removed record
            emitter.label("__rt_json_recursion_unlink_done");
            emitter.instruction("ret");                                         // leave the result registers untouched
        }
    }
}
