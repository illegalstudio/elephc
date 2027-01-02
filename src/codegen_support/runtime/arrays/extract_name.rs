//! Purpose:
//! Emits the `__rt_extract_copy_name`, `__rt_extract_prefix_name` and `__rt_extract_deref`
//! runtime helpers backing the PHP builtin `extract()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::arrays::extract::emit_extract` for every target.
//! - `__rt_extract` / `__rt_extract_entry` in `extract_run.rs` (name building and payload reduction).
//!
//! Key details:
//! - `__rt_extract_prefix_name` builds `prefix` + `_` + `name`, matching php-src's
//!   `php_prefix_varname` with `add_underscore = true`; the result is a heap copy owned by the
//!   caller, which either hands it to the scope (insert) or releases it (update/reject).
//! - `__rt_extract_deref` reduces wrapped payloads to a concrete (tag, lo, hi) triple: tag 7
//!   (boxed Mixed) unwraps through `__rt_mixed_unbox` and tag 11 (reference cells and
//!   caller-reference markers) first loads the cell word they point at, so array entries holding
//!   references import the same value php-src's `ZVAL_DEREF` would copy.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

use super::extract::{TAG_NESTED_MIXED, TAG_REFERENCE};

/// Emits the name-building and payload-reduction helpers for the host target.
pub(super) fn emit_extract_name_helpers(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_copy_name_x86_64(emitter);
        emit_prefix_name_x86_64(emitter);
        emit_deref_x86_64(emitter);
    } else {
        emit_copy_name_aarch64(emitter);
        emit_prefix_name_aarch64(emitter);
        emit_deref_aarch64(emitter);
    }
}

/// Emits the AArch64 `__rt_extract_copy_name(x0=src, x1=len) -> x0=dst` heap copy.
fn emit_copy_name_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract_copy_name ---");
    emitter.label_global("__rt_extract_copy_name");
    emitter.instruction("sub sp, sp, #48");                                     // reserve the copy frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame linkage across the allocator call
    emitter.instruction("add x29, sp, #32");
    emitter.instruction("stp x19, x20, [sp, #16]");                             // preserve source and length
    emitter.instruction("str x21, [sp, #8]");                                   // preserve the destination pointer
    emitter.instruction("mov x19, x0");                                         // keep the source bytes
    emitter.instruction("mov x20, x1");                                         // keep the byte count
    emitter.instruction("cbz x20, __rt_extract_copy_name_zero");               // empty names are never copied by extract
    emitter.instruction("mov x0, x20");                                         // request len bytes from the heap
    emitter.instruction("bl __rt_heap_alloc");
    emitter.instruction("mov x21, x0");                                         // keep the destination across the copy loop
    emitter.instruction("mov x9, #0");                                          // byte index
    emitter.label("__rt_extract_copy_name_loop");
    emitter.instruction("cmp x9, x20");                                         // stop after the final byte
    emitter.instruction("b.hs __rt_extract_copy_name_done");
    emitter.instruction("ldrb w10, [x19, x9]");                                 // load one source byte
    emitter.instruction("strb w10, [x21, x9]");                                 // store one destination byte
    emitter.instruction("add x9, x9, #1");                                      // advance the byte index
    emitter.instruction("b __rt_extract_copy_name_loop");
    emitter.label("__rt_extract_copy_name_done");
    emitter.instruction("mov x0, x21");                                         // return the heap copy
    emitter.instruction("b __rt_extract_copy_name_out");
    emitter.label("__rt_extract_copy_name_zero");
    emitter.instruction("mov x0, #0");                                          // defensive empty-name result
    emitter.label("__rt_extract_copy_name_out");
    emitter.instruction("ldr x21, [sp, #8]");
    emitter.instruction("ldp x19, x20, [sp, #16]");
    emitter.instruction("ldp x29, x30, [sp, #32]");
    emitter.instruction("add sp, sp, #48");
    emitter.instruction("ret");
}

/// Emits the AArch64 `__rt_extract_prefix_name(x0=pptr, x1=plen, x2=nptr, x3=nlen) -> x0=dst`.
fn emit_prefix_name_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract_prefix_name ---");
    emitter.label_global("__rt_extract_prefix_name");
    emitter.instruction("sub sp, sp, #64");                                     // reserve the join frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame linkage across the allocator call
    emitter.instruction("add x29, sp, #48");
    emitter.instruction("stp x19, x20, [sp, #32]");                             // preserve prefix pointer and length
    emitter.instruction("stp x21, x22, [sp, #16]");                             // preserve name pointer and length
    emitter.instruction("str x23, [sp, #8]");                                   // preserve the destination pointer
    emitter.instruction("mov x19, x0");                                         // keep the prefix bytes
    emitter.instruction("mov x20, x1");                                         // keep the prefix length
    emitter.instruction("mov x21, x2");                                         // keep the name bytes
    emitter.instruction("mov x22, x3");                                         // keep the name length
    emitter.instruction("add x0, x20, x22");                                    // total = plen + nlen + 1 underscore
    emitter.instruction("add x0, x0, #1");
    emitter.instruction("bl __rt_heap_alloc");
    emitter.instruction("mov x23, x0");                                         // keep the destination across the copy loops
    emitter.instruction("mov x9, #0");                                          // prefix byte index
    emitter.label("__rt_extract_prefix_name_prefix_loop");
    emitter.instruction("cmp x9, x20");                                         // stop after the final prefix byte
    emitter.instruction("b.hs __rt_extract_prefix_name_underscore");
    emitter.instruction("ldrb w10, [x19, x9]");                                 // load one prefix byte
    emitter.instruction("strb w10, [x23, x9]");                                 // store one prefix byte
    emitter.instruction("add x9, x9, #1");                                      // advance the prefix index
    emitter.instruction("b __rt_extract_prefix_name_prefix_loop");
    emitter.label("__rt_extract_prefix_name_underscore");
    emitter.instruction("mov w10, #95");                                        // '_' joins the prefix and the name
    emitter.instruction("strb w10, [x23, x20]");                                // store the underscore after the prefix
    emitter.instruction("mov x9, #0");                                          // name byte index
    emitter.instruction("add x11, x20, #1");                                    // destination index starts past the underscore
    emitter.label("__rt_extract_prefix_name_name_loop");
    emitter.instruction("cmp x9, x22");                                         // stop after the final name byte
    emitter.instruction("b.hs __rt_extract_prefix_name_done");
    emitter.instruction("ldrb w10, [x21, x9]");                                 // load one name byte
    emitter.instruction("strb w10, [x23, x11]");                                // store one joined byte
    emitter.instruction("add x9, x9, #1");                                      // advance the name index
    emitter.instruction("add x11, x11, #1");                                    // advance the destination index
    emitter.instruction("b __rt_extract_prefix_name_name_loop");
    emitter.label("__rt_extract_prefix_name_done");
    emitter.instruction("mov x0, x23");                                         // return the joined heap copy
    emitter.instruction("ldr x23, [sp, #8]");
    emitter.instruction("ldp x21, x22, [sp, #16]");
    emitter.instruction("ldp x19, x20, [sp, #32]");
    emitter.instruction("ldp x29, x30, [sp, #48]");
    emitter.instruction("add sp, sp, #64");
    emitter.instruction("ret");
}

/// Emits the AArch64 `__rt_extract_deref(x0=tag, x1=lo, x2=hi) -> (x0, x1, x2)` reducer.
fn emit_deref_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract_deref ---");
    emitter.label_global("__rt_extract_deref");
    emitter.instruction("stp x29, x30, [sp, #-48]!");                           // save frame linkage across the unbox calls
    emitter.instruction("mov x29, sp");
    emitter.instruction("stp x19, x20, [sp, #16]");                             // preserve the triple across calls
    emitter.instruction("str x21, [sp, #32]");
    emitter.instruction("mov x19, x0");                                         // keep the runtime tag
    emitter.instruction("mov x20, x1");                                         // keep the low payload word
    emitter.instruction("mov x21, x2");                                         // keep the high payload word
    emitter.label("__rt_extract_deref_loop");
    emitter.instruction(&format!("cmp x19, #{TAG_NESTED_MIXED}"));              // boxed Mixed payloads unwrap directly
    emitter.instruction("b.eq __rt_extract_deref_unbox");
    emitter.instruction(&format!("cmp x19, #{TAG_REFERENCE}"));                 // reference payloads point at their cell
    emitter.instruction("b.ne __rt_extract_deref_done");
    emitter.instruction("cbz x20, __rt_extract_deref_null");                    // a null reference word reads as null
    emitter.instruction("ldr x20, [x20]");                                      // load the cell the reference points at
    emitter.instruction("mov x21, #0");                                         // reference payloads carry no high word
    emitter.label("__rt_extract_deref_unbox");
    emitter.instruction("mov x0, x20");                                         // unwrap the boxed cell
    emitter.instruction("bl __rt_mixed_unbox");
    emitter.instruction("mov x19, x0");                                         // keep the unwrapped tag
    emitter.instruction("mov x20, x1");                                         // keep the unwrapped low word
    emitter.instruction("mov x21, x2");                                         // keep the unwrapped high word
    emitter.instruction("b __rt_extract_deref_loop");                           // re-check the unwrapped triple
    emitter.label("__rt_extract_deref_null");
    emitter.instruction("mov x19, #8");                                         // null reference words read as PHP null
    emitter.instruction("mov x20, #0");
    emitter.instruction("mov x21, #0");
    emitter.label("__rt_extract_deref_done");
    emitter.instruction("mov x0, x19");                                         // return the concrete tag
    emitter.instruction("mov x1, x20");                                         // return the concrete low word
    emitter.instruction("mov x2, x21");                                         // return the concrete high word
    emitter.instruction("ldr x21, [sp, #32]");
    emitter.instruction("ldp x19, x20, [sp, #16]");
    emitter.instruction("ldp x29, x30, [sp], #48");
    emitter.instruction("ret");
}

/// Emits the x86_64 `__rt_extract_copy_name(rdi=src, rsi=len) -> rax=dst` heap copy.
fn emit_copy_name_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract_copy_name ---");
    emitter.label_global("__rt_extract_copy_name");
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("push rbx");                                            // preserve the source pointer
    emitter.instruction("push r12");                                            // preserve the byte count
    emitter.instruction("sub rsp, 16");                                         // reserve the destination slot, keeping calls aligned
    emitter.instruction("mov rbx, rdi");                                        // keep the source bytes
    emitter.instruction("mov r12, rsi");                                        // keep the byte count
    emitter.instruction("test r12, r12");                                       // empty names are never copied by extract
    emitter.instruction("jz __rt_extract_copy_name_zero");
    emitter.instruction("mov rax, r12");                                        // request len bytes from the heap
    emitter.instruction("call __rt_heap_alloc");
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the destination pointer
    emitter.instruction("xor r8, r8");                                          // byte index
    emitter.label("__rt_extract_copy_name_loop");
    emitter.instruction("cmp r8, r12");                                         // stop after the final byte
    emitter.instruction("jae __rt_extract_copy_name_done");
    emitter.instruction("movzx r9d, BYTE PTR [rbx + r8]");                      // load one source byte
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // reload the destination pointer
    emitter.instruction("mov BYTE PTR [r10 + r8], r9b");                        // store one destination byte
    emitter.instruction("add r8, 1");                                           // advance the byte index
    emitter.instruction("jmp __rt_extract_copy_name_loop");
    emitter.label("__rt_extract_copy_name_done");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the heap copy
    emitter.instruction("jmp __rt_extract_copy_name_out");
    emitter.label("__rt_extract_copy_name_zero");
    emitter.instruction("xor eax, eax");                                        // defensive empty-name result
    emitter.label("__rt_extract_copy_name_out");
    emitter.instruction("add rsp, 16");                                         // release the destination slot
    emitter.instruction("pop r12");                                             // restore the byte count register
    emitter.instruction("pop rbx");                                             // restore the source register
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");
}

/// Emits the x86_64 `__rt_extract_prefix_name(rdi, rsi, rdx, rcx) -> rax=dst` joiner.
fn emit_prefix_name_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract_prefix_name ---");
    emitter.label_global("__rt_extract_prefix_name");
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("push rbx");                                            // preserve the prefix pointer
    emitter.instruction("push r12");                                            // preserve the prefix length
    emitter.instruction("push r13");                                            // preserve the name pointer
    emitter.instruction("push r14");                                            // preserve the name length
    emitter.instruction("sub rsp, 16");                                         // reserve the destination slot, keeping calls aligned
    emitter.instruction("mov rbx, rdi");                                        // keep the prefix bytes
    emitter.instruction("mov r12, rsi");                                        // keep the prefix length
    emitter.instruction("mov r13, rdx");                                        // keep the name bytes
    emitter.instruction("mov r14, rcx");                                        // keep the name length
    emitter.instruction("lea rax, [r12 + r14 + 1]");                            // total = plen + nlen + 1 underscore
    emitter.instruction("call __rt_heap_alloc");
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep the destination pointer
    emitter.instruction("xor r8, r8");                                          // prefix byte index
    emitter.label("__rt_extract_prefix_name_prefix_loop");
    emitter.instruction("cmp r8, r12");                                         // stop after the final prefix byte
    emitter.instruction("jae __rt_extract_prefix_name_underscore");
    emitter.instruction("movzx r9d, BYTE PTR [rbx + r8]");                      // load one prefix byte
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the destination pointer
    emitter.instruction("mov BYTE PTR [r10 + r8], r9b");                        // store one prefix byte
    emitter.instruction("add r8, 1");                                           // advance the prefix index
    emitter.instruction("jmp __rt_extract_prefix_name_prefix_loop");
    emitter.label("__rt_extract_prefix_name_underscore");
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the destination pointer
    emitter.instruction("mov BYTE PTR [r10 + r12], 95");                        // '_' joins the prefix and the name
    emitter.instruction("xor r8, r8");                                          // name byte index
    emitter.instruction("lea r11, [r12 + 1]");                                  // destination index starts past the underscore
    emitter.label("__rt_extract_prefix_name_name_loop");
    emitter.instruction("cmp r8, r14");                                         // stop after the final name byte
    emitter.instruction("jae __rt_extract_prefix_name_done");
    emitter.instruction("movzx r9d, BYTE PTR [r13 + r8]");                      // load one name byte
    emitter.instruction("mov r10, QWORD PTR [rbp - 40]");                       // reload the destination pointer
    emitter.instruction("mov BYTE PTR [r10 + r11], r9b");                       // store one joined byte
    emitter.instruction("add r8, 1");                                           // advance the name index
    emitter.instruction("add r11, 1");                                          // advance the destination index
    emitter.instruction("jmp __rt_extract_prefix_name_name_loop");
    emitter.label("__rt_extract_prefix_name_done");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // return the joined heap copy
    emitter.instruction("add rsp, 16");                                         // release the destination slot
    emitter.instruction("pop r14");                                             // restore the name length register
    emitter.instruction("pop r13");                                             // restore the name pointer register
    emitter.instruction("pop r12");                                             // restore the prefix length register
    emitter.instruction("pop rbx");                                             // restore the prefix pointer register
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");
}

/// Emits the x86_64 `__rt_extract_deref(rax=tag, rdi=lo, rdx=hi) -> (rax, rdi, rdx)` reducer.
fn emit_deref_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: extract_deref ---");
    emitter.label_global("__rt_extract_deref");
    emitter.instruction("push rbp");                                            // preserve the caller frame
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base
    emitter.instruction("push rbx");                                            // preserve the runtime tag
    emitter.instruction("push r12");                                            // preserve the low payload word
    emitter.instruction("push r13");                                            // preserve the high payload word
    emitter.instruction("sub rsp, 8");                                          // keep nested calls aligned
    emitter.instruction("mov rbx, rax");                                        // keep the runtime tag
    emitter.instruction("mov r12, rdi");                                        // keep the low payload word
    emitter.instruction("mov r13, rdx");                                        // keep the high payload word
    emitter.label("__rt_extract_deref_loop");
    emitter.instruction(&format!("cmp rbx, {TAG_NESTED_MIXED}"));               // boxed Mixed payloads unwrap directly
    emitter.instruction("je __rt_extract_deref_unbox");
    emitter.instruction(&format!("cmp rbx, {TAG_REFERENCE}"));                  // reference payloads point at their cell
    emitter.instruction("jne __rt_extract_deref_done");
    emitter.instruction("test r12, r12");                                       // a null reference word reads as null
    emitter.instruction("jz __rt_extract_deref_null");
    emitter.instruction("mov r12, QWORD PTR [r12]");                            // load the cell the reference points at
    emitter.instruction("xor r13d, r13d");                                      // reference payloads carry no high word
    emitter.label("__rt_extract_deref_unbox");
    emitter.instruction("mov rax, r12");                                        // unwrap the boxed cell
    emitter.instruction("call __rt_mixed_unbox");
    emitter.instruction("mov rbx, rax");                                        // keep the unwrapped tag
    emitter.instruction("mov r12, rdi");                                        // keep the unwrapped low word
    emitter.instruction("mov r13, rdx");                                        // keep the unwrapped high word
    emitter.instruction("jmp __rt_extract_deref_loop");                         // re-check the unwrapped triple
    emitter.label("__rt_extract_deref_null");
    emitter.instruction("mov rbx, 8");                                          // null reference words read as PHP null
    emitter.instruction("xor r12d, r12d");
    emitter.instruction("xor r13d, r13d");
    emitter.label("__rt_extract_deref_done");
    emitter.instruction("mov rax, rbx");                                        // return the concrete tag
    emitter.instruction("mov rdi, r12");                                        // return the concrete low word
    emitter.instruction("mov rdx, r13");                                        // return the concrete high word
    emitter.instruction("add rsp, 8");                                          // release the alignment slot
    emitter.instruction("pop r13");                                             // restore the high word register
    emitter.instruction("pop r12");                                             // restore the low word register
    emitter.instruction("pop rbx");                                             // restore the tag register
    emitter.instruction("pop rbp");                                             // restore the caller frame
    emitter.instruction("ret");
}
