//! Purpose:
//! Emits `__rt_stdclass_adopt_references`, which makes the properties of an `(object)` cast share
//! the PHP references its source array holds.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `super`.
//!
//! Key details:
//! - The cast copies every element by value first; this pass then replaces the entry of each
//!   element that belongs to a reference set with the set's own cell (runtime tag 11), so writes
//!   through either side are seen by both.
//! - A cell the source array is the only owner of is left as a plain copy, as PHP's array
//!   duplication does.
//! - Property names are strings, so an integer array key is rendered before the lookup.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;
use crate::codegen_support::runtime::reference_cells::emit_branch_if_symbol_cell;

/// Emits the helper. Inputs: the stdClass instance and its source associative array.
pub fn emit_stdclass_adopt_references(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stdclass_adopt_references ---");
    emitter.label_global("__rt_stdclass_adopt_references");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// AArch64 body: `x0` = object, `x1` = source hash.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #96");                                     // frame: object, source, cursor, key, cell, digits, fp/lr
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the object
    emitter.instruction("str x1, [sp, #8]");                                    // save the source array
    emitter.instruction("str xzr, [sp, #16]");                                  // start at the first entry
    emitter.label("__rt_stdclass_adopt_loop");
    emitter.instruction("ldr x0, [sp, #8]");                                    // reload the source array
    emitter.instruction("ldr x1, [sp, #16]");                                   // reload the cursor
    emitter.instruction("bl __rt_hash_iter_next");                              // fetch the next entry with its reference cell intact
    emitter.instruction("cmn x0, #1");                                          // is the walk over?
    emitter.instruction("b.eq __rt_stdclass_adopt_done");                       // every entry has been considered
    emitter.instruction("str x0, [sp, #16]");                                   // save the next cursor
    emitter.instruction("cmp x5, #11");                                         // is this element a member of a reference set?
    emitter.instruction("b.ne __rt_stdclass_adopt_loop");                       // plain elements were already copied
    emit_branch_if_symbol_cell(emitter, "x3", ["x9", "x10"], "__rt_stdclass_adopt_shared");
    emitter.instruction("ldr w9, [x3, #-12]");                                  // read the cell's owner count
    emitter.instruction("cmp w9, #1");                                          // is the source array its only owner?
    emitter.instruction("b.eq __rt_stdclass_adopt_loop");                       // a sole owner keeps the plain copy
    emitter.label("__rt_stdclass_adopt_shared");
    emitter.instruction("str x1, [sp, #24]");                                   // save the key pointer or integer key
    emitter.instruction("str x2, [sp, #32]");                                   // save the key length
    emitter.instruction("str x3, [sp, #40]");                                   // save the reference cell
    emitter.instruction("cmn x2, #1");                                          // is this an integer key?
    emitter.instruction("b.ne __rt_stdclass_adopt_named");                      // string keys already name the property
    emitter.instruction("mov x0, x1");                                          // pass the integer key
    emitter.instruction("add x1, sp, #48");                                     // render it into the frame's digit buffer
    emitter.instruction("bl __rt_itoa_into");                                   // x0 = digits, x1 = length
    emitter.instruction("str x0, [sp, #24]");                                   // the property name is the rendered key
    emitter.instruction("str x1, [sp, #32]");                                   // with its digit count
    emitter.label("__rt_stdclass_adopt_named");
    emitter.instruction("ldr x0, [sp, #40]");                                   // pass the reference cell
    emitter.instruction("bl __rt_incref");                                      // the property joins the reference set
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the object
    emitter.instruction("ldr x0, [x9, #8]");                                    // load its property hash
    emitter.instruction("ldr x1, [sp, #24]");                                   // pass the property name
    emitter.instruction("ldr x2, [sp, #32]");                                   // pass the name length
    emitter.instruction("ldr x3, [sp, #40]");                                   // pass the reference cell as the value
    emitter.instruction("mov x4, #0");                                          // reference entries carry no high word
    emitter.instruction("mov x5, #11");                                         // runtime tag 11 = managed reference cell
    emitter.instruction("bl __rt_hash_set_value");                              // replace the copied entry, releasing the copy
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the object
    emitter.instruction("str x0, [x9, #8]");                                    // publish the possibly moved property hash
    emitter.instruction("b __rt_stdclass_adopt_loop");                          // continue with the next element
    emitter.label("__rt_stdclass_adopt_done");
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the frame
    emitter.instruction("ret");                                                 // return to generated code
}

/// x86_64 body: `rdi` = object, `rsi` = source hash.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 80");                                         // reserve object, source, cursor, key, cell and digits
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the object
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the source array
    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // start at the first entry
    emitter.label("__rt_stdclass_adopt_loop");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // reload the source array
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // reload the cursor
    emitter.instruction("call __rt_hash_iter_next");                            // fetch the next entry with its reference cell intact
    emitter.instruction("cmp rax, -1");                                         // is the walk over?
    emitter.instruction("je __rt_stdclass_adopt_done");                         // every entry has been considered
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the next cursor
    emitter.instruction("cmp r9, 11");                                          // is this element a member of a reference set?
    emitter.instruction("jne __rt_stdclass_adopt_loop");                        // plain elements were already copied
    emit_branch_if_symbol_cell(emitter, "rcx", ["r10", "r11"], "__rt_stdclass_adopt_shared");
    emitter.instruction("cmp DWORD PTR [rcx - 12], 1");                         // is the source array the cell's only owner?
    emitter.instruction("je __rt_stdclass_adopt_loop");                         // a sole owner keeps the plain copy
    emitter.label("__rt_stdclass_adopt_shared");
    emitter.instruction("mov QWORD PTR [rbp - 32], rdi");                       // save the key pointer or integer key
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // save the key length
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // save the reference cell
    emitter.instruction("cmp rdx, -1");                                         // is this an integer key?
    emitter.instruction("jne __rt_stdclass_adopt_named");                       // string keys already name the property
    emitter.instruction("lea rsi, [rbp - 80]");                                 // render it into the frame's digit buffer
    emitter.instruction("call __rt_itoa_into");                                 // rax = digits, rdx = length
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // the property name is the rendered key
    emitter.instruction("mov QWORD PTR [rbp - 40], rdx");                       // with its digit count
    emitter.label("__rt_stdclass_adopt_named");
    emitter.instruction("mov rax, QWORD PTR [rbp - 48]");                       // pass the reference cell
    emitter.instruction("call __rt_incref");                                    // the property joins the reference set
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the object
    emitter.instruction("mov rdi, QWORD PTR [r10 + 8]");                        // load its property hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // pass the property name
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // pass the name length
    emitter.instruction("mov rcx, QWORD PTR [rbp - 48]");                       // pass the reference cell as the value
    emitter.instruction("xor r8d, r8d");                                        // reference entries carry no high word
    emitter.instruction("mov r9, 11");                                          // runtime tag 11 = managed reference cell
    emitter.instruction("call __rt_hash_set_value");                            // replace the copied entry, releasing the copy
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the object
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // publish the possibly moved property hash
    emitter.instruction("jmp __rt_stdclass_adopt_loop");                        // continue with the next element
    emitter.label("__rt_stdclass_adopt_done");
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // return to generated code
}
