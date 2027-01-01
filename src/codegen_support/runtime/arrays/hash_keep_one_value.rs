//! Purpose:
//! Emits `__rt_hash_keep_one_value`, which nulls every value of a private hash except the one
//! under a given key.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `super`.
//!
//! Key details:
//! - A `foreach` over a plain object walks a projected copy of its properties. The copy must not
//!   keep unvisited values alive, or `unset()` in the body would delay their destructors.
//! - Keys and positions stay, so the walk still resumes by key.
//! - The table must have one owner, so replacing values never moves it.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the helper. Inputs: the table and the kept key's two words.
pub fn emit_hash_keep_one_value(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: hash_keep_one_value ---");
    emitter.label_global("__rt_hash_keep_one_value");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
}

/// AArch64 body: `x0` = table, `x1`/`x2` = kept key.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #80");                                     // frame: table, kept key, cursor and linkage
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the frame
    emitter.instruction("str x0, [sp, #0]");                                    // save the table
    emitter.instruction("str x1, [sp, #8]");                                    // save the kept key low word
    emitter.instruction("str x2, [sp, #16]");                                   // save the kept key high word
    emitter.instruction("str xzr, [sp, #24]");                                  // start at the first entry
    emitter.label("__rt_hash_keep_one_value_loop");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the table
    emitter.instruction("ldr x1, [sp, #24]");                                   // reload the cursor
    emitter.instruction("bl __rt_hash_iter_next");                              // x0=cursor, x1/x2=key, x5=value tag
    emitter.instruction("cmn x0, #1");                                          // is the walk over?
    emitter.instruction("b.eq __rt_hash_keep_one_value_done");                  // every entry has been considered
    emitter.instruction("str x0, [sp, #24]");                                   // save the next cursor
    emitter.instruction("cmp x5, #8");                                          // does the entry already hold null?
    emitter.instruction("b.eq __rt_hash_keep_one_value_loop");                  // nothing to release
    emitter.instruction("ldr x9, [sp, #8]");                                    // reload the kept key low word
    emitter.instruction("cmp x1, x9");                                          // same key pointer or integer?
    emitter.instruction("b.ne __rt_hash_keep_one_value_clear");                 // another entry gives up its value
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload the kept key high word
    emitter.instruction("cmp x2, x9");                                          // same length or integer marker?
    emitter.instruction("b.eq __rt_hash_keep_one_value_loop");                  // the current entry keeps its value
    emitter.label("__rt_hash_keep_one_value_clear");
    emitter.instruction("ldr x0, [sp, #0]");                                    // pass the table
    emitter.instruction("mov x3, #0");                                          // null has no low payload
    emitter.instruction("mov x4, #0");                                          // null has no high payload
    emitter.instruction("mov x5, #8");                                          // runtime tag 8 = null
    emitter.instruction("bl __rt_hash_set_value");                              // drop the entry's owner, keeping its key and position
    emitter.instruction("str x0, [sp, #0]");                                    // keep the table pointer current
    emitter.instruction("b __rt_hash_keep_one_value_loop");                     // continue with the next entry
    emitter.label("__rt_hash_keep_one_value_done");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the frame
    emitter.instruction("ret");                                                 // return to generated code
}

/// x86_64 body: `rdi` = table, `rsi`/`rdx` = kept key.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 32");                                         // frame: table, kept key and cursor
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the table
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the kept key low word
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the kept key high word
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // start at the first entry
    emitter.label("__rt_hash_keep_one_value_loop_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the table
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // reload the cursor
    emitter.instruction("call __rt_hash_iter_next");                            // rax=cursor, rdi/rdx=key, r9=value tag
    emitter.instruction("cmp rax, -1");                                         // is the walk over?
    emitter.instruction("je __rt_hash_keep_one_value_done_x86");                // every entry has been considered
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the next cursor
    emitter.instruction("cmp r9, 8");                                           // does the entry already hold null?
    emitter.instruction("je __rt_hash_keep_one_value_loop_x86");                // nothing to release
    emitter.instruction("cmp rdi, QWORD PTR [rbp - 16]");                       // same key pointer or integer?
    emitter.instruction("jne __rt_hash_keep_one_value_clear_x86");              // another entry gives up its value
    emitter.instruction("cmp rdx, QWORD PTR [rbp - 24]");                       // same length or integer marker?
    emitter.instruction("je __rt_hash_keep_one_value_loop_x86");                // the current entry keeps its value
    emitter.label("__rt_hash_keep_one_value_clear_x86");
    emitter.instruction("mov rsi, rdi");                                        // pass the key low word
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // pass the table
    emitter.instruction("xor ecx, ecx");                                        // null has no low payload
    emitter.instruction("xor r8d, r8d");                                        // null has no high payload
    emitter.instruction("mov r9, 8");                                           // runtime tag 8 = null
    emitter.instruction("call __rt_hash_set_value");                            // drop the entry's owner, keeping its key and position
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the table pointer current
    emitter.instruction("jmp __rt_hash_keep_one_value_loop_x86");               // continue with the next entry
    emitter.label("__rt_hash_keep_one_value_done_x86");
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // return to generated code
}
