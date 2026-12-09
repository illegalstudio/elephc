//! Purpose:
//! Emits `__rt_array_fill_run`, the one routine that appends a run of identical 8-byte slots to a
//! packed array, shared by every fill site (`array_fill`, `array_pad`).
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//! - `__rt_array_fill`, `__rt_array_fill_refcounted` and `__rt_array_pad_refcounted`.
//!
//! Key details:
//! - The destination must be a unique packed array with room for the whole run: the callers size
//!   it up front (`array_fill` allocates `count` slots, `array_pad` the padded length), so the run
//!   never grows it and never re-checks capacity per element.
//! - The run does not stamp the array's value_type tag. A refcounted caller appends the first copy
//!   through `__rt_array_push_refcounted` (which stamps the tag from the payload's heap kind) and
//!   hands the remaining copies to this routine with the retain flag set.
//! - With the retain flag set the payload gains one reference per appended slot.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// array_fill_run: append `n` copies of one 8-byte value.
/// Input:  x0 / rdi = destination array, x1 / rsi = n, x2 / rdx = 8-byte value, x3 / rcx = retain flag
/// Output: x0 / rax = the destination array (unchanged)
pub fn emit_array_fill_run(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_fill_run_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_fill_run ---");
    emitter.label_global("__rt_array_fill_run");
    emitter.instruction("cmp x1, #0");                                          // an empty run appends nothing
    emitter.instruction("b.le __rt_array_fill_run_done");                       // return the array untouched
    emitter.instruction("ldr x9, [x0]");                                        // x9 = current length
    emitter.instruction("add x10, x0, #24");                                    // x10 = data base
    emitter.instruction("add x10, x10, x9, lsl #3");                            // x10 = first slot of the run
    emitter.instruction("mov x11, #0");                                         // x11 = slots written
    emitter.label("__rt_array_fill_run_store");
    emitter.instruction("str x2, [x10, x11, lsl #3]");                          // slot = value
    emitter.instruction("add x11, x11, #1");                                    // one more slot written
    emitter.instruction("cmp x11, x1");                                         // whole run written?
    emitter.instruction("b.lt __rt_array_fill_run_store");                      // keep storing
    emitter.instruction("add x9, x9, x1");                                      // length += n
    emitter.instruction("str x9, [x0]");                                        // publish the new length
    emitter.instruction("cbz x3, __rt_array_fill_run_done");                    // scalar payloads need no references
    emitter.instruction("sub sp, sp, #48");                                     // frame: [0] array, [8] remaining, [16] payload
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // set up the frame pointer
    emitter.instruction("str x0, [sp]");                                        // keep the array
    emitter.instruction("str x1, [sp, #8]");                                    // keep the remaining retain count
    emitter.instruction("str x2, [sp, #16]");                                   // keep the payload
    emitter.label("__rt_array_fill_run_retain");
    emitter.instruction("ldr x0, [sp, #16]");                                   // the payload
    emitter.instruction("bl __rt_incref");                                      // one more owner for this slot
    emitter.instruction("ldr x1, [sp, #8]");                                    // remaining
    emitter.instruction("sub x1, x1, #1");                                      // one fewer
    emitter.instruction("str x1, [sp, #8]");                                    // persist
    emitter.instruction("cbnz x1, __rt_array_fill_run_retain");                 // retain once per slot
    emitter.instruction("ldr x0, [sp]");                                        // return the array
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.label("__rt_array_fill_run_done");
    emitter.instruction("ret");                                                 // return the array
}

/// x86_64 Linux variant of `__rt_array_fill_run`.
fn emit_array_fill_run_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_fill_run ---");
    emitter.label_global("__rt_array_fill_run");
    emitter.instruction("mov rax, rdi");                                        // the result is the destination array
    emitter.instruction("test rsi, rsi");                                       // an empty (or negative) run appends nothing
    emitter.instruction("jle __rt_array_fill_run_done");                        // return the array untouched
    emitter.instruction("mov r8, QWORD PTR [rdi]");                             // r8 = current length
    emitter.instruction("lea r9, [rdi + 24 + r8 * 8]");                         // r9 = first slot of the run
    emitter.instruction("xor r10d, r10d");                                      // r10 = slots written
    emitter.label("__rt_array_fill_run_store");
    emitter.instruction("mov QWORD PTR [r9 + r10 * 8], rdx");                   // slot = value
    emitter.instruction("add r10, 1");                                          // one more slot written
    emitter.instruction("cmp r10, rsi");                                        // whole run written?
    emitter.instruction("jl __rt_array_fill_run_store");                        // keep storing
    emitter.instruction("add r8, rsi");                                         // length += n
    emitter.instruction("mov QWORD PTR [rdi], r8");                             // publish the new length
    emitter.instruction("test rcx, rcx");                                       // scalar payloads need no references
    emitter.instruction("jz __rt_array_fill_run_done");                         // nothing to retain
    emitter.instruction("push rbp");                                            // frame for the incref calls
    emitter.instruction("mov rbp, rsp");                                        // establish the frame base
    emitter.instruction("sub rsp, 32");                                         // [rbp-8] array, [rbp-16] remaining, [rbp-24] payload
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the array
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the remaining retain count
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // keep the payload
    emitter.label("__rt_array_fill_run_retain");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // the payload
    emitter.instruction("call __rt_incref");                                    // one more owner for this slot
    emitter.instruction("sub QWORD PTR [rbp - 16], 1");                         // one fewer to retain
    emitter.instruction("jnz __rt_array_fill_run_retain");                      // retain once per slot
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // return the array
    emitter.instruction("add rsp, 32");                                         // release the spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.label("__rt_array_fill_run_done");
    emitter.instruction("ret");                                                 // return the array
}
