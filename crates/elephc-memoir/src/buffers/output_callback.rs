//! Purpose:
//! Stages and retires the argument and replacement owners of a native output callback.
//!
//! Called from:
//! - The compiler's output-handler adapter, which supplies the result mapping rule.
//!
//! Key details:
//! - The boxed argument container remains owned through the callback and result mapping.
//! - A replacement buffer becomes an exceptional owner before argument cleanup can reenter.

use crate::{
    Arch, Emitter,
    callables::{
        argument_storage,
        layout::{self as callable_layout, DescriptorField},
    },
    guarded_owners::{emit_detach_in_frame, emit_publish_in_frame},
};

/// Emits `__rt_ob_invoke_descriptor`: invoke an AOT callable descriptor as an
/// output handler.
///
/// Inputs match the handler stub ABI: `x0`/`rdi` = descriptor pointer (env),
/// `x1`/`rsi` = buffer pointer, `x2`/`rdx` = buffer length, `x3`/`rcx` = phase.
/// The caller-supplied mapper converts the result to a replacement triple before
/// argument cleanup, so identity handlers may return an argument cell.
pub fn emit_invoke_descriptor(emitter: &mut impl Emitter, map_result: &str) {
    if emitter.arch() == Arch::X86_64 {
        emit_invoke_descriptor_x86_64(emitter, map_result);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: ob_invoke_descriptor ---");
    emitter.label_global("__rt_ob_invoke_descriptor");
    // frame: [0]=descriptor, [8]=phase/replaced, [16]=scratch/rep ptr, [24]=cell/rep len, [32]=container
    emitter.instruction("sub sp, sp, #128");                                    // allocate the invoke-descriptor frame
    emitter.instruction("stp x29, x30, [sp, #112]");                            // save frame pointer and return address
    emitter.instruction("add x29, sp, #112");                                   // establish the invoke-descriptor frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the callable descriptor pointer
    emitter.instruction("str x3, [sp, #8]");                                    // save the phase argument
    // -- persist the buffer bytes as an owned string and box it (tag 1) --
    // (the buffer pointer/length already sit in x1/x2, str_persist's input pair)
    emitter.instruction("bl __rt_str_persist");                                 // copy the buffer prefix into an owned heap string
    emitter.instruction("str x1, [sp, #16]");                                   // save the persisted string pointer
    crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::STRING);                                          // runtime tag 1 = string payload
    emitter.instruction("bl __rt_mixed_from_value");                            // box (and retain) the string into a Mixed cell
    emitter.instruction("str x0, [sp, #24]");                                   // save the boxed buffer-string cell
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload the persisted string pointer
    emitter.instruction("bl __rt_decref_any");                                  // drop the extra string retain (the cell owns it)
    // -- build the 2-element invoker argument array --
    emitter.instruction("mov x0, #2");                                          // two visible handler arguments
    crate::values::packed_slots::emit_array_new_word_slot_width(emitter);
    emitter.instruction("bl __rt_array_new");                                   // allocate the invoker argument array
    emitter.instruction("ldr x1, [sp, #24]");                                   // append value = the boxed buffer-string cell
    argument_storage::emit_append_owned_cell(emitter, 16, 24);
    emitter.instruction("ldr x1, [sp, #8]");                                    // phase value = the saved phase argument
    emitter.instruction("mov x2, #0");                                          // integer payloads do not use a high word
    crate::emit_load_value_tag(emitter, "x0", crate::ValueTag::INT);                                          // runtime tag 0 = integer payload
    emitter.instruction("bl __rt_mixed_from_value");                            // box the phase into a Mixed cell
    emitter.instruction("str x0, [sp, #24]");                                   // save the boxed phase cell
    emitter.instruction("mov x1, x0");                                          // append value = the boxed phase cell
    emitter.instruction("ldr x0, [sp, #16]");                                   // append target = the argument array
    argument_storage::emit_append_owned_cell(emitter, 16, 24);
    // -- box the argument array itself as a Mixed indexed array (tag 4) --
    argument_storage::emit_box_arguments(emitter, 16, 32);
    emitter.instruction("ldr x0, [sp, #32]");                                   // retain the boxed argument container throughout PHP execution
    emit_publish_in_frame(emitter, 48, 80);
    // -- call the descriptor's uniform invoker --
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the callable descriptor pointer
    callable_layout::emit_load_descriptor_field(emitter, "x10", "x9", DescriptorField::Invoker);
    emitter.instruction("cbz x10, __rt_ob_invoke_desc_missing");                // no invoker recorded, pass the raw bytes through
    emitter.instruction("mov x0, x9");                                          // invoker arg0 = the callable descriptor
    emitter.instruction("ldr x1, [sp, #32]");                                   // invoker arg1 = the boxed argument container
    emitter.instruction("blr x10");                                             // run the handler to boxed Mixed result
    // -- map the result BEFORE releasing the container (aliasing safety) --
    emitter.instruction(&format!("bl {map_result}"));                           // map the result cell to the replacement triple
    emitter.instruction("str x0, [sp, #8]");                                    // save the replaced flag
    emitter.instruction("str x1, [sp, #16]");                                   // save the replacement string pointer
    emitter.instruction("str x2, [sp, #24]");                                   // save the replacement string length
    emitter.instruction("cmp x0, #0");                                          // only successful replacements own their returned pointer
    emitter.instruction("csel x0, x1, xzr, ne");                                // guard no owner on pass-through results
    emit_publish_in_frame(emitter, 80, 112);
    emit_detach_in_frame(emitter, 48, 80);
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the boxed argument container
    emitter.instruction("bl __rt_decref_any");                                  // release the argument container (cascades to cells)
    emit_detach_in_frame(emitter, 80, 112);
    emitter.instruction("ldr x0, [sp, #8]");                                    // return the replaced flag
    emitter.instruction("ldr x1, [sp, #16]");                                   // return the replacement string pointer
    emitter.instruction("ldr x2, [sp, #24]");                                   // return the replacement string length
    emitter.instruction("b __rt_ob_invoke_desc_done");                          // finish
    emitter.label("__rt_ob_invoke_desc_missing");
    emit_detach_in_frame(emitter, 48, 80);
    emitter.instruction("ldr x0, [sp, #32]");                                   // reload the boxed argument container
    emitter.instruction("bl __rt_decref_any");                                  // release the unused argument container
    emitter.instruction("mov x0, #0");                                          // report pass-through (no invoker)
    emitter.label("__rt_ob_invoke_desc_done");
    emitter.instruction("ldp x29, x30, [sp, #112]");                            // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the invoke-descriptor frame
    emitter.instruction("ret");                                                 // return the replacement triple
}

/// Emits the Linux x86_64 variant of `__rt_ob_invoke_descriptor`.
fn emit_invoke_descriptor_x86_64(emitter: &mut impl Emitter, map_result: &str) {
    emitter.blank();
    emitter.comment("--- runtime: ob_invoke_descriptor ---");
    emitter.label_global("__rt_ob_invoke_descriptor");
    // frame: [rbp-8]=descriptor, [rbp-16]=phase/replaced, [rbp-24]=scratch/rep ptr,
    //        [rbp-32]=cell/rep len, [rbp-40]=container
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the invoke-descriptor frame pointer
    emitter.instruction("sub rsp, 112");                                        // reserve the invoke-descriptor local slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the callable descriptor pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rcx");                       // save the phase argument
    // -- persist the buffer bytes as an owned string and box it (tag 1) --
    emitter.instruction("mov rax, rsi");                                        // str_persist source pointer = buffer pointer
    emitter.instruction("call __rt_str_persist");                               // copy the buffer prefix into an owned heap string
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the persisted string pointer
    emitter.instruction("mov rdi, rax");                                        // Mixed payload low word = the string pointer
    emitter.instruction("mov rsi, rdx");                                        // Mixed payload high word = the string length
    crate::emit_load_value_tag(emitter, "eax", crate::ValueTag::STRING);                                          // runtime tag 1 = string payload
    emitter.instruction("call __rt_mixed_from_value");                          // box (and retain) the string into a Mixed cell
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the boxed buffer-string cell
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // reload the persisted string pointer
    emitter.instruction("call __rt_decref_any");                                // drop the extra string retain (the cell owns it)
    // -- build the 2-element invoker argument array --
    emitter.instruction("mov edi, 2");                                          // two visible handler arguments
    emitter.instruction("mov esi, 8");                                          // elem_size = 8 (Mixed cell pointers)
    emitter.instruction("call __rt_array_new");                                 // allocate the invoker argument array
    emitter.instruction("mov rdi, rax");                                        // append target = the argument array
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // append value = the boxed buffer-string cell
    argument_storage::emit_append_owned_cell(emitter, 24, 32);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // Mixed payload low word = the phase value
    emitter.instruction("xor esi, esi");                                        // integer payloads do not use a high word
    crate::emit_load_value_tag(emitter, "eax", crate::ValueTag::INT);
    emitter.instruction("call __rt_mixed_from_value");                          // box the phase into a Mixed cell
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the boxed phase cell
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // append target = the argument array
    emitter.instruction("mov rsi, rax");                                        // append value = the boxed phase cell
    argument_storage::emit_append_owned_cell(emitter, 24, 32);
    // -- box the argument array itself as a Mixed indexed array (tag 4) --
    argument_storage::emit_box_arguments(emitter, 24, 40);
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // guard the caller-owned argument container across PHP exceptions
    emit_publish_in_frame(emitter, 48, 80);
    // -- call the descriptor's uniform invoker --
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the callable descriptor pointer
    callable_layout::emit_load_descriptor_field(emitter, "r11", "r10", DescriptorField::Invoker);
    emitter.instruction("test r11, r11");                                       // does the descriptor carry an invoker?
    emitter.instruction("jz __rt_ob_invoke_desc_missing_x86");                  // no invoker recorded, pass the raw bytes through
    emitter.instruction("mov rdi, r10");                                        // invoker arg0 = the callable descriptor
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // invoker arg1 = the boxed argument container
    emitter.instruction("call r11");                                            // run the handler to boxed Mixed result
    // -- map the result BEFORE releasing the container (aliasing safety) --
    emitter.instruction(&format!("call {map_result}"));                         // map the result cell to the replacement triple
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the replaced flag
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // save the replacement string pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // save the replacement string length
    emitter.instruction("test rax, rax");                                       // distinguish owned replacement bytes from pass-through state
    emitter.instruction("mov eax, 0");                                          // initialize an empty exceptional owner without changing flags
    emitter.instruction("cmovnz rax, rdi");                                     // retain only the actual replacement owner
    emit_publish_in_frame(emitter, 80, 112);
    emit_detach_in_frame(emitter, 48, 80);
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the boxed argument container
    emitter.instruction("call __rt_decref_any");                                // release the argument container (cascades to cells)
    emit_detach_in_frame(emitter, 80, 112);
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // return the replaced flag
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // return the replacement string pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // return the replacement string length
    emitter.instruction("jmp __rt_ob_invoke_desc_done_x86");                    // finish
    emitter.label("__rt_ob_invoke_desc_missing_x86");
    emit_detach_in_frame(emitter, 48, 80);
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // reload the boxed argument container
    emitter.instruction("call __rt_decref_any");                                // release the unused argument container
    emitter.instruction("xor eax, eax");                                        // report pass-through (no invoker)
    emitter.label("__rt_ob_invoke_desc_done_x86");
    emitter.instruction("add rsp, 112");                                        // release the invoke-descriptor local slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the replacement triple
}
