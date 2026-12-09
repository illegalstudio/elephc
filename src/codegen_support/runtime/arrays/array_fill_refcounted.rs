//! Purpose:
//! Emits the `__rt_array_fill_refcounted`, `__rt_array_new` runtime helper assembly for array fill refcounted.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Array helpers operate on runtime array headers and element cells; mutations must respect capacity and COW contracts.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// array_fill_refcounted: create an array filled with copies of a borrowed refcounted payload.
/// Input: x0 = start_index (ignored), x1 = count, x2 = borrowed heap pointer
/// Output: x0 = pointer to new array with count retained copies of the payload
pub fn emit_array_fill_refcounted(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_fill_refcounted_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_fill_refcounted ---");
    emitter.label_global("__rt_array_fill_refcounted");

    // -- set up stack frame, save count and payload --
    emitter.instruction("sub sp, sp, #48");                                     // allocate stack frame
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // set up new frame pointer
    emitter.instruction("str x1, [sp, #0]");                                    // save element count
    emitter.instruction("str x2, [sp, #8]");                                    // save borrowed payload pointer

    // -- create destination array --
    emitter.instruction("mov x0, x1");                                          // use count as destination capacity
    emitter.instruction("mov x1, #8");                                          // use 8-byte slots for heap pointers
    emitter.instruction("bl __rt_array_new");                                   // allocate destination array
    emitter.instruction("str x0, [sp, #16]");                                   // save destination array pointer

    // -- append retained copies of the payload --
    //    The first copy goes through the push helper, which stamps the array's value_type from the
    //    payload's heap kind; the rest is one shared run that retains per slot.
    emitter.instruction("ldr x4, [sp, #0]");                                    // reload count
    emitter.instruction("cmp x4, #0");                                          // nothing to append for an empty fill
    emitter.instruction("b.le __rt_array_fill_ref_done");                       // return the empty array
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload borrowed payload pointer
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload destination array pointer
    emitter.instruction("bl __rt_array_push_refcounted");                       // append the first retained copy and stamp the value_type
    emitter.instruction("str x0, [sp, #16]");                                   // persist destination pointer
    emitter.instruction("ldr x1, [sp, #0]");                                    // count
    emitter.instruction("sub x1, x1, #1");                                      // the copies left after the first
    emitter.instruction("ldr x2, [sp, #8]");                                    // borrowed payload pointer
    emitter.instruction("mov x3, #1");                                          // retain one reference per slot
    emitter.instruction("bl __rt_array_fill_run");                              // append the remaining retained copies
    emitter.instruction("str x0, [sp, #16]");                                   // persist destination pointer

    emitter.label("__rt_array_fill_ref_done");
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload destination array pointer
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return filled array
}

/// x86_64 Linux variant of `emit_array_fill_refcounted`.
/// Input: rsi = count, rdx = borrowed payload pointer
/// Output: rax = pointer to new array with count retained copies of the payload
fn emit_array_fill_refcounted_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_fill_refcounted ---");
    emitter.label_global("__rt_array_fill_refcounted");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving array-fill spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for count, payload, destination array, and loop index bookkeeping
    emitter.instruction("sub rsp, 32");                                         // reserve aligned spill slots for count, payload, destination array, and loop index bookkeeping
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // preserve the requested element count across destination-array allocation and append helper calls
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // preserve the borrowed payload pointer across destination-array allocation and append helper calls
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // initialize the fill loop index spill slot to the first destination payload slot
    emitter.instruction("mov rdi, rsi");                                        // pass the requested element count as the destination indexed-array capacity to the x86_64 constructor
    emitter.instruction("mov rsi, 8");                                          // use 8-byte payload slots because the destination indexed array stores retained child pointers
    emitter.instruction("call __rt_array_new");                                 // allocate the destination indexed array through the shared x86_64 constructor
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the destination indexed-array pointer across repeated refcounted append helper calls
    emitter.instruction("cmp QWORD PTR [rbp - 8], 0");                          // nothing to append for an empty fill
    emitter.instruction("jle __rt_array_fill_ref_done_x86");                    // return the empty destination array
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // the destination indexed array
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // the borrowed payload pointer
    emitter.instruction("call __rt_array_push_refcounted");                     // append the first retained copy, which stamps the value_type from the payload's heap kind
    emitter.instruction("mov rdi, rax");                                        // the destination array after the first append
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // the requested element count
    emitter.instruction("sub rsi, 1");                                          // the copies left after the first
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // the borrowed payload pointer
    emitter.instruction("mov ecx, 1");                                          // retain one reference per slot
    emitter.instruction("call __rt_array_fill_run");                            // append the remaining retained copies
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // persist the destination array pointer
    emitter.label("__rt_array_fill_ref_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the filled destination indexed-array pointer in the standard x86_64 integer result register
    emitter.instruction("add rsp, 32");                                         // release the array-fill spill slots before returning
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning
    emitter.instruction("ret");                                                 // return the filled destination indexed-array pointer in rax
}
