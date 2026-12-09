//! Purpose:
//! Emits the `__rt_array_fill`, `__rt_array_new` runtime helper assembly for array fill.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Array helpers operate on runtime array headers and element cells; mutations must respect capacity and COW contracts.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_array_fill` runtime helper that creates a PHP array filled with a scalar value.
///
/// ABI contract (ARM64):
///   - Input: x0 = start_index (unused for indexed arrays), x1 = element count, x2 = fill value
///   - Output: x0 = pointer to newly allocated array with `count` elements set to `value`
///
/// Behavior:
///   - Delegates to `emit_array_fill_linux_x86_64` on x86_64 targets; ARM64 code is emitted inline.
///   - Allocates a new array via `__rt_array_new`, then fills each slot with the scalar value
///     using a tight loop. The array header length is set to `count` before return.
///   - Respects COW semantics: the returned array owns its storage exclusively.
///   - Takes ownership of caller-saved registers; all other registers are preserved.
pub fn emit_array_fill(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_fill_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_fill ---");
    emitter.label_global("__rt_array_fill");

    // -- set up stack frame, save arguments --
    emitter.instruction("sub sp, sp, #48");                                     // allocate 48 bytes on the stack
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // set up new frame pointer
    emitter.instruction("str x1, [sp, #0]");                                    // save count
    emitter.instruction("str x2, [sp, #8]");                                    // save fill value

    // -- create new array with capacity = count --
    emitter.instruction("mov x0, x1");                                          // x0 = capacity = count
    emitter.instruction("mov x1, #8");                                          // x1 = elem_size = 8 (integers)
    emitter.instruction("bl __rt_array_new");                                   // allocate new array
    emitter.instruction("str x0, [sp, #16]");                                   // save new array pointer

    // -- fill array with the value --
    emitter.instruction("ldr x1, [sp, #0]");                                    // x1 = count
    emitter.instruction("ldr x2, [sp, #8]");                                    // x2 = fill value
    emitter.instruction("mov x3, #0");                                          // scalar payload: nothing to retain
    emitter.instruction("bl __rt_array_fill_run");                              // append count copies and publish the length (x0 = array)

    // -- tear down stack frame and return --
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return with x0 = filled array
}

/// Emits the x86_64 Linux variant of the `__rt_array_fill` runtime helper.
///
/// ABI contract (x86_64 System V):
///   - Input: rdi = start_index (unused), rsi = element count, rdx = fill value
///   - Output: rax = pointer to newly allocated array with `count` elements set to `value`
///
/// Behavior:
///   - Mirrors the ARM64 variant but uses x86_64 registers and calling convention.
///   - Allocates via `__rt_array_new`, fills payload slots in a tight loop, then sets the array header length.
///   - Respects COW semantics; returned array owns its storage exclusively.
///   - Preserves all callee-saved registers; takes ownership of caller-saved registers.
fn emit_array_fill_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_fill ---");
    emitter.label_global("__rt_array_fill");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving scalar fill spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for count, value, destination array, and loop index bookkeeping
    emitter.instruction("sub rsp, 32");                                         // reserve aligned spill slots for count, value, destination array, and loop index bookkeeping
    emitter.instruction("mov QWORD PTR [rbp - 8], rsi");                        // preserve the requested element count across destination-array allocation and fill bookkeeping
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // preserve the scalar fill payload across destination-array allocation and fill bookkeeping
    emitter.instruction("mov rdi, rsi");                                        // pass the requested element count as the destination indexed-array capacity to the x86_64 constructor
    emitter.instruction("mov rsi, 8");                                          // use 8-byte payload slots because this helper fills scalar indexed arrays
    emitter.instruction("call __rt_array_new");                                 // allocate the destination indexed array through the shared x86_64 constructor
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the destination indexed-array pointer while the fill loop writes payload slots
    emitter.instruction("mov rdi, rax");                                        // the empty destination array
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // the requested element count
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // the scalar fill payload
    emitter.instruction("xor ecx, ecx");                                        // scalar payload: nothing to retain
    emitter.instruction("call __rt_array_fill_run");                            // append count copies and publish the length (rax = array)
    emitter.instruction("add rsp, 32");                                         // release the scalar fill spill slots before returning
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning
    emitter.instruction("ret");                                                 // return the filled destination indexed-array pointer in rax
}
