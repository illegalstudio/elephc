//! Purpose:
//! Emits `__rt_stdclass_reference_cell`, the cell a by-reference argument binds on a
//! `stdClass` property.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `super`.
//!
//! Key details:
//! - The property entry becomes a managed reference cell (runtime tag 11), so the callee and
//!   every read or write through the object see one value.
//! - A missing property is created as null, as PHP does when it is passed by reference.
//! - The returned cell is borrowed from the entry; the alias that binds it takes its own owner.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the helper. Inputs: the object, the property name pointer and its length.
pub fn emit_stdclass_reference_cell(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stdclass_reference_cell ---");
    emitter.label_global("__rt_stdclass_reference_cell");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// AArch64 body: `x0` = object, `x1`/`x2` = name.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #64");                                     // frame: object, name, length, cell value and linkage
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the object
    emitter.instruction("str x1, [sp, #8]");                                    // save the name pointer
    emitter.instruction("str x2, [sp, #16]");                                   // save the name length
    emitter.instruction("ldr x0, [x0, #8]");                                    // load the property hash
    emitter.instruction("cbnz x0, __rt_stdclass_refcell_unique");               // an existing table only needs to be private
    emitter.instruction("mov x0, #8");                                          // initial capacity
    emitter.instruction("mov x1, #7");                                          // boxed Mixed values
    emitter.instruction("bl __rt_hash_new");                                    // allocate the first property table
    emitter.instruction("b __rt_stdclass_refcell_publish");                     // a new table is already private
    emitter.label("__rt_stdclass_refcell_unique");
    emitter.instruction("bl __rt_hash_ensure_unique");                          // split a shared table before binding into it
    emitter.label("__rt_stdclass_refcell_publish");
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the object
    emitter.instruction("str x0, [x9, #8]");                                    // publish the table this object owns
    emitter.instruction("ldr x1, [sp, #8]");                                    // pass the property name
    emitter.instruction("ldr x2, [sp, #16]");                                   // pass the name length
    emitter.instruction("bl __rt_hash_get");                                    // x0=found, x1=value, x3=tag
    emitter.instruction("cbz x0, __rt_stdclass_refcell_missing");               // a missing property starts as null
    // -- the lookup dereferences a reference entry, so read the entry itself --
    emitter.instruction("ldr x9, [x4, #40]");                                   // load the tag the entry stores
    emitter.instruction("cmp x9, #11");                                         // is the property already a reference?
    emitter.instruction("b.ne __rt_stdclass_refcell_promote");                  // a plain value moves into a new cell
    emitter.instruction("ldr x9, [x4, #24]");                                   // load the cell the entry holds
    emitter.instruction("str x9, [sp, #24]");                                   // keep the existing cell
    emitter.instruction("b __rt_stdclass_refcell_share");                       // return the existing cell
    emitter.label("__rt_stdclass_refcell_promote");
    emitter.instruction("str x1, [sp, #32]");                                   // keep the boxed value
    emitter.instruction("mov x0, x1");                                          // pass the boxed value
    emitter.instruction("bl __rt_incref");                                      // the new cell owns it once the entry lets go
    emitter.instruction("b __rt_stdclass_refcell_allocate");                    // wrap the value
    emitter.label("__rt_stdclass_refcell_missing");
    emitter.instruction("mov x0, #8");                                          // tag 8 = null
    emitter.instruction("mov x1, #0");                                          // no low payload
    emitter.instruction("mov x2, #0");                                          // no high payload
    emitter.instruction("bl __rt_mixed_from_value");                            // box the initial null
    emitter.instruction("str x0, [sp, #32]");                                   // keep the boxed value
    emitter.label("__rt_stdclass_refcell_allocate");
    emitter.instruction("mov x0, #7");                                          // the cell stores a boxed Mixed
    emitter.instruction("bl __rt_reference_cell_new");                          // allocate the property's cell
    emitter.instruction("ldr x9, [sp, #32]");                                   // reload the boxed value
    emitter.instruction("str x9, [x0]");                                        // move it into the cell
    emitter.instruction("str x0, [sp, #24]");                                   // keep the cell
    emitter.instruction("mov x3, x0");                                          // the entry stores the cell
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the object
    emitter.instruction("ldr x0, [x9, #8]");                                    // pass the property table
    emitter.instruction("ldr x1, [sp, #8]");                                    // pass the property name
    emitter.instruction("ldr x2, [sp, #16]");                                   // pass the name length
    emitter.instruction("mov x4, #0");                                          // reference entries carry no high word
    emitter.instruction("mov x5, #11");                                         // runtime tag 11 = managed reference cell
    emitter.instruction("bl __rt_hash_set_value");                              // the entry takes the cell and releases the old value
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the object
    emitter.instruction("str x0, [x9, #8]");                                    // publish the possibly moved table
    emitter.label("__rt_stdclass_refcell_share");
    emitter.instruction("ldr x0, [sp, #24]");                                   // return the cell
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the frame
    emitter.instruction("ret");                                                 // return the cell
}

/// x86_64 body: `rdi` = object, `rsi`/`rdx` = name.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 48");                                         // frame: object, name, length, cell and value
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the object
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the name pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the name length
    emitter.instruction("mov rax, QWORD PTR [rdi + 8]");                        // load the property hash
    emitter.instruction("test rax, rax");                                       // is there a table yet?
    emitter.instruction("jne __rt_stdclass_refcell_unique_x86");                // an existing table only needs to be private
    emitter.instruction("mov rdi, 8");                                          // initial capacity
    emitter.instruction("mov rsi, 7");                                          // boxed Mixed values
    emitter.instruction("call __rt_hash_new");                                  // allocate the first property table
    emitter.instruction("jmp __rt_stdclass_refcell_publish_x86");               // a new table is already private
    emitter.label("__rt_stdclass_refcell_unique_x86");
    emitter.instruction("mov rdi, rax");                                        // pass the existing table
    emitter.instruction("call __rt_hash_ensure_unique");                        // split a shared table before binding into it
    emitter.label("__rt_stdclass_refcell_publish_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the object
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // publish the table this object owns
    emitter.instruction("mov rdi, rax");                                        // pass the table
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the property name
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // pass the name length
    emitter.instruction("call __rt_hash_get");                                  // rax=found, rdi=value, rcx=tag
    emitter.instruction("test rax, rax");                                       // is the property there?
    emitter.instruction("je __rt_stdclass_refcell_missing_x86");                // a missing property starts as null
    // -- the lookup dereferences a reference entry, so read the entry itself --
    emitter.instruction("cmp QWORD PTR [r8 + 40], 11");                         // is the property already a reference?
    emitter.instruction("jne __rt_stdclass_refcell_promote_x86");               // a plain value moves into a new cell
    emitter.instruction("mov r10, QWORD PTR [r8 + 24]");                        // load the cell the entry holds
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // keep the existing cell
    emitter.instruction("jmp __rt_stdclass_refcell_share_x86");                 // return the existing cell
    emitter.label("__rt_stdclass_refcell_promote_x86");
    emitter.instruction("mov QWORD PTR [rbp - 40], rdi");                       // keep the boxed value
    emitter.instruction("mov rax, rdi");                                        // pass the boxed value
    emitter.instruction("call __rt_incref");                                    // the new cell owns it once the entry lets go
    emitter.instruction("jmp __rt_stdclass_refcell_allocate_x86");              // wrap the value
    emitter.label("__rt_stdclass_refcell_missing_x86");
    emitter.instruction("mov rax, 8");                                          // tag 8 = null
    emitter.instruction("xor edi, edi");                                        // no low payload
    emitter.instruction("xor esi, esi");                                        // no high payload
    emitter.instruction("call __rt_mixed_from_value");                          // box the initial null
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep the boxed value
    emitter.label("__rt_stdclass_refcell_allocate_x86");
    emitter.instruction("mov rdi, 7");                                          // the cell stores a boxed Mixed
    emitter.instruction("call __rt_reference_cell_new");                        // allocate the property's cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the boxed value
    emitter.instruction("mov QWORD PTR [rax], r10");                            // move it into the cell
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the cell
    emitter.instruction("mov rcx, rax");                                        // the entry stores the cell
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the object
    emitter.instruction("mov rdi, QWORD PTR [r10 + 8]");                        // pass the property table
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // pass the property name
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // pass the name length
    emitter.instruction("xor r8d, r8d");                                        // reference entries carry no high word
    emitter.instruction("mov r9, 11");                                          // runtime tag 11 = managed reference cell
    emitter.instruction("call __rt_hash_set_value");                            // the entry takes the cell and releases the old value
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the object
    emitter.instruction("mov QWORD PTR [r10 + 8], rax");                        // publish the possibly moved table
    emitter.label("__rt_stdclass_refcell_share_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // return the cell
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // return the cell
}
