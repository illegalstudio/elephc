//! Purpose:
//! Emits the `__rt_array_reverse`, `__rt_array_new` runtime helper assembly for array reverse.
//! Keeps PHP array/hash storage, heap ownership, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::arrays`.
//!
//! Key details:
//! - Array helpers operate on runtime array headers and element cells; mutations must respect capacity and COW contracts.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits the `__rt_array_reverse` runtime helper for ARM64.
///
/// Allocates a new array with the same capacity as the source, then copies
/// source elements in reverse order into the destination. The source array is
/// not modified; a new array is always returned.
///
/// Input: x0 = pointer to source array header (length at offset 0, data at offset 24)
/// Output: x0 = pointer to new reversed array header (same length, reversed element order)
///
/// Preserves: x29 (frame pointer), x30 (link register)
/// Clobbers: x0-x9 (caller-saved registers used for loop bookkeeping and allocation)
pub fn emit_array_reverse(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_reverse_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_reverse ---");
    emitter.label_global("__rt_array_reverse");

    // -- set up stack frame, save source array info --
    emitter.instruction("sub sp, sp, #48");                                     // allocate 48 bytes on the stack
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // set up new frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save source array pointer
    emitter.instruction("ldr x9, [x0]");                                        // x9 = source array length
    emitter.instruction("str x9, [sp, #8]");                                    // save length to stack

    // -- create new array with same capacity --
    emitter.instruction("mov x0, x9");                                          // x0 = capacity = source length
    emitter.instruction("mov x1, #8");                                          // x1 = elem_size = 8 (integers)
    emitter.instruction("bl __rt_array_new");                                   // allocate new array, x0 = new array ptr
    emitter.instruction("str x0, [sp, #16]");                                   // save new array pointer

    // -- set up copy loop: copy elements in reverse --
    emitter.instruction("ldr x1, [sp, #0]");                                    // x1 = source array pointer
    emitter.instruction("ldr x9, [sp, #8]");                                    // x9 = length
    emitter.instruction("add x2, x1, #24");                                     // x2 = source data base
    emitter.instruction("add x3, x0, #24");                                     // x3 = dest data base
    emitter.instruction("sub x4, x9, #1");                                      // x4 = src_index = length - 1 (start from end)
    emitter.instruction("mov x5, #0");                                          // x5 = dst_index = 0

    // -- copy loop: read from end, write to start --
    emitter.label("__rt_array_reverse_loop");
    emitter.instruction("cmp x4, #0");                                          // check if src_index < 0
    emitter.instruction("b.lt __rt_array_reverse_done");                        // if so, copying is complete
    emitter.instruction("ldr x6, [x2, x4, lsl #3]");                            // x6 = source[src_index]
    emitter.instruction("str x6, [x3, x5, lsl #3]");                            // dest[dst_index] = x6
    emitter.instruction("sub x4, x4, #1");                                      // src_index -= 1
    emitter.instruction("add x5, x5, #1");                                      // dst_index += 1
    emitter.instruction("b __rt_array_reverse_loop");                           // continue loop

    // -- set length on new array and return --
    emitter.label("__rt_array_reverse_done");
    emitter.instruction("ldr x0, [sp, #16]");                                   // x0 = new array pointer
    emitter.instruction("ldr x9, [sp, #8]");                                    // x9 = length
    emitter.instruction("str x9, [x0]");                                        // set new array length = source length

    // -- tear down stack frame and return --
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // deallocate stack frame
    emitter.instruction("ret");                                                 // return with x0 = new reversed array
}

/// Emits `__rt_array_reverse_str`: reverse a STRING array into a new one.
///
/// String slots are 16-byte `(ptr, len)` descriptors, which the 8-byte generic copier reads as
/// two unrelated words — `array_reverse(["a","b"])` refused at the gate for exactly that
/// reason. Each element is re-persisted through `__rt_array_push_str` rather than having its
/// descriptor copied, so the new array owns its bytes and no aliasing question arises with the
/// source's lifetime.
pub fn emit_array_reverse_str(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_array_reverse_str_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: array_reverse_str ---");
    emitter.label_global("__rt_array_reverse_str");

    // Frame: [0]=source [8]=length [16]=destination [24]=index, linkage at [32].
    emitter.instruction("sub sp, sp, #48");                                     // adjust the value
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save the register pair
    emitter.instruction("add x29, sp, #32");                                    // compute the address or sum
    emitter.instruction("str x0, [sp, #0]");                                    // the source array
    emitter.instruction("ldr x9, [x0]");                                        // its length
    emitter.instruction("str x9, [sp, #8]");                                    // move the value

    emitter.instruction("mov x0, x9");                                          // capacity = source length
    emitter.instruction("mov x1, #16");                                         // 16-byte (ptr, len) slots
    emitter.instruction("bl __rt_array_new");                                   // call __rt_array_new
    emitter.instruction("str x0, [sp, #16]");                                   // the destination array

    emitter.instruction("ldr x9, [sp, #8]");                                    // load the field
    emitter.instruction("sub x9, x9, #1");                                      // walk the source from its last slot
    emitter.instruction("str x9, [sp, #24]");                                   // move the value

    emitter.label("__rt_ars_loop");
    emitter.instruction("ldr x9, [sp, #24]");                                   // load the field
    emitter.instruction("cmp x9, #0");                                          // compare against the expected value
    emitter.instruction("b.lt __rt_ars_done");                                  // every slot is copied
    emitter.instruction("ldr x10, [sp, #0]");                                   // load the field
    emitter.instruction("add x10, x10, #24");                                   // the source data base
    emitter.instruction("add x10, x10, x9, lsl #4");                            // this slot's address
    emitter.instruction("ldr x1, [x10]");                                       // the string pointer
    emitter.instruction("ldr x2, [x10, #8]");                                   // and its length
    emitter.instruction("ldr x0, [sp, #16]");                                   // load the field
    emitter.instruction("bl __rt_array_push_str");                              // persist into the destination
    emitter.instruction("str x0, [sp, #16]");                                   // the append may have grown it
    emitter.instruction("ldr x9, [sp, #24]");                                   // load the field
    emitter.instruction("sub x9, x9, #1");                                      // adjust the value
    emitter.instruction("str x9, [sp, #24]");                                   // move the value
    emitter.instruction("b __rt_ars_loop");                                     // branch to __rt_ars_loop

    emitter.label("__rt_ars_done");
    emitter.instruction("ldr x0, [sp, #16]");                                   // the reversed array
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the saved pair
    emitter.instruction("add sp, sp, #48");                                     // compute the address or sum
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the x86_64 form of [`emit_array_reverse_str`].
fn emit_array_reverse_str_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_reverse_str ---");
    emitter.label_global("__rt_array_reverse_str");

    // Frame: [rbp-8]=source [rbp-16]=length [rbp-24]=destination [rbp-32]=index.
    emitter.instruction("push rbp");                                            // preserve the register on the stack
    emitter.instruction("mov rbp, rsp");                                        // move the value
    emitter.instruction("sub rsp, 32");                                         // adjust the value
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // the source array
    emitter.instruction("mov r9, QWORD PTR [rdi]");                             // its length
    emitter.instruction("mov QWORD PTR [rbp - 16], r9");                        // move the value

    emitter.instruction("mov rdi, r9");                                         // capacity = source length
    emitter.instruction("mov rsi, 16");                                         // 16-byte (ptr, len) slots
    emitter.instruction("call __rt_array_new");                                 // call __rt_array_new
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // the destination array

    emitter.instruction("mov r9, QWORD PTR [rbp - 16]");                        // move the value
    emitter.instruction("sub r9, 1");                                           // walk the source from its last slot
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // move the value

    emitter.label("__rt_ars_loop_x");
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // move the value
    emitter.instruction("test r9, r9");                                         // test the flag or mask
    emitter.instruction("js __rt_ars_done_x");                                  // every slot is copied
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // move the value
    emitter.instruction("shl r9, 4");                                           // this slot's byte offset
    emitter.instruction("lea r10, [r10 + r9 + 24]");                            // its address past the header
    emitter.instruction("mov rsi, QWORD PTR [r10]");                            // the string pointer
    emitter.instruction("mov rdx, QWORD PTR [r10 + 8]");                        // and its length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // move the value
    emitter.instruction("call __rt_array_push_str");                            // persist into the destination
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // the append may have grown it
    emitter.instruction("mov r9, QWORD PTR [rbp - 32]");                        // move the value
    emitter.instruction("sub r9, 1");                                           // adjust the value
    emitter.instruction("mov QWORD PTR [rbp - 32], r9");                        // move the value
    emitter.instruction("jmp __rt_ars_loop_x");                                 // branch to __rt_ars_loop_x

    emitter.label("__rt_ars_done_x");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // the reversed array
    emitter.instruction("add rsp, 32");                                         // compute the address or sum
    emitter.instruction("pop rbp");                                             // restore the register from the stack
    emitter.instruction("ret");                                                 // return to the caller
}

/// Emits the x86_64 Linux variant of the `__rt_array_reverse` runtime helper.
///
/// Allocates a new indexed array via `__rt_array_new`, then copies source elements
/// in reverse order into the destination. The source array is not modified.
///
/// Input: rdi = pointer to source indexed-array header (length at offset 0, data at offset 24)
/// Output: rax = pointer to new reversed indexed-array header (same length, reversed element order)
///
/// Preserves: rbp (frame pointer)
/// Clobbers: rax, rcx, r8, r9, r10, r11, and caller-saved registers used for loop bookkeeping
fn emit_array_reverse_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: array_reverse ---");
    emitter.label_global("__rt_array_reverse");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer before reserving scalar reverse spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the source indexed-array pointer, source length, and reversed result pointer
    emitter.instruction("sub rsp, 32");                                         // reserve aligned spill slots for the scalar reverse bookkeeping while keeping constructor calls 16-byte aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the source indexed-array pointer across the reversed-array constructor call
    emitter.instruction("mov r10, QWORD PTR [rdi]");                            // load the source indexed-array logical length before constructing the reversed result array
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // preserve the source indexed-array logical length across the constructor call and reverse-copy loop
    emitter.instruction("mov rdi, r10");                                        // pass the source indexed-array logical length as the reversed-array capacity to the shared constructor
    emitter.instruction("mov rsi, 8");                                          // request 8-byte scalar payload slots for the reversed indexed array
    emitter.instruction("call __rt_array_new");                                 // allocate the reversed indexed array through the shared x86_64 constructor
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // preserve the reversed indexed-array pointer across the scalar reverse-copy loop
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the source indexed-array pointer after the constructor clobbered caller-saved registers
    emitter.instruction("lea r8, [r8 + 24]");                                   // compute the first scalar payload slot address in the source indexed array
    emitter.instruction("mov r9, QWORD PTR [rbp - 24]");                        // reload the reversed indexed-array pointer before seeding the reverse-copy loop
    emitter.instruction("lea r9, [r9 + 24]");                                   // compute the first scalar payload slot address in the reversed indexed array
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the source indexed-array logical length after the constructor clobbered caller-saved registers
    emitter.instruction("xor ecx, ecx");                                        // initialize the reversed destination cursor at the front of the reversed indexed array

    emitter.label("__rt_array_reverse_loop_x86");
    emitter.instruction("cmp rcx, r10");                                        // compare the reversed destination cursor against the source indexed-array logical length
    emitter.instruction("jge __rt_array_reverse_done_x86");                     // finish once every source scalar payload has been copied into the reversed indexed array
    emitter.instruction("mov r11, r10");                                        // seed the source reverse index from the source indexed-array logical length
    emitter.instruction("sub r11, rcx");                                        // back up the source reverse index by the number of already-copied scalar payloads
    emitter.instruction("sub r11, 1");                                          // land on the current source scalar payload that must appear next in reverse order
    emitter.instruction("mov rax, QWORD PTR [r8 + r11 * 8]");                   // load the current reverse-ordered scalar payload from the source indexed array
    emitter.instruction("mov QWORD PTR [r9 + rcx * 8], rax");                   // store that scalar payload into the next front slot of the reversed indexed array
    emitter.instruction("add rcx, 1");                                          // advance the reversed destination cursor after copying one reverse-ordered scalar payload
    emitter.instruction("jmp __rt_array_reverse_loop_x86");                     // continue copying reverse-ordered scalar payloads until the source array is exhausted

    emitter.label("__rt_array_reverse_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // reload the reversed indexed-array pointer before publishing its logical length
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // reload the source indexed-array logical length before storing it into the reversed array header
    emitter.instruction("mov QWORD PTR [rax], r10");                            // store the full source indexed-array logical length as the reversed array length
    emitter.instruction("add rsp, 32");                                         // release the scalar reverse spill slots before returning to the caller
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer after the scalar reverse helper completes
    emitter.instruction("ret");                                                 // return the reversed indexed-array pointer in rax
}
