//! Purpose:
//! Emits the PHP bytewise `str_rot13` runtime helper for AArch64 and x86_64.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - Only ASCII letters are rotated; high bytes, NUL, and punctuation are copied.
//! - The destination is reserved through the concat allocator and published afterward.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits a length-preserving ROT13 transform for the active target.
pub fn emit_str_rot13(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_str_rot13_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: str_rot13 ---");
    emitter.label_global("__rt_str_rot13");
    // -- preserve the source pair across the reservation call --
    emitter.instruction("sub sp, sp, #48");                                     // reserve source, result, and linkage slots
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save the frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the runtime frame
    emitter.instruction("stp x1, x2, [sp]");                                    // save the input string pair

    // -- reserve exactly the source length before writing anything --
    emitter.instruction("mov x0, x2");                                          // reserve exactly the source length
    emitter.instruction("bl __rt_concat_reserve");                              // allocate scratch or owned storage
    emitter.instruction("str x0, [sp, #16]");                                   // save the destination start
    emitter.instruction("mov x9, x0");                                          // initialize the destination cursor

    // -- rotate one byte per iteration --
    emitter.instruction("ldp x1, x2, [sp]");                                    // restore the input string pair
    emitter.instruction("mov x10, x2");                                         // count bytes remaining

    emitter.label("__rt_str_rot13_loop");
    emitter.instruction("cbz x10, __rt_str_rot13_done");                        // stop after the final input byte
    emitter.instruction("ldrb w11, [x1], #1");                                  // read one unsigned PHP byte
    emitter.instruction("cmp w11, #65");                                        // check the upper-case range start
    emitter.instruction("b.lo __rt_str_rot13_lower");                           // smaller bytes may be lower-case letters
    emitter.instruction("cmp w11, #90");                                        // check the upper-case range end
    emitter.instruction("b.hi __rt_str_rot13_lower");                           // larger bytes may be lower-case letters
    emitter.instruction("cmp w11, #77");                                        // A through M rotate forward
    emitter.instruction("b.hi __rt_str_rot13_upper_wrap");                      // N through Z rotate backward
    emitter.instruction("add w11, w11, #13");                                   // move the upper-case letter forward
    emitter.instruction("b __rt_str_rot13_store");                              // write the rotated byte
    emitter.label("__rt_str_rot13_upper_wrap");
    emitter.instruction("sub w11, w11, #13");                                   // wrap the upper-case letter backward
    emitter.instruction("b __rt_str_rot13_store");                              // write the rotated byte

    // -- lower-case letters, or a byte copied unchanged --
    emitter.label("__rt_str_rot13_lower");
    emitter.instruction("cmp w11, #97");                                        // check the lower-case range start
    emitter.instruction("b.lo __rt_str_rot13_store");                           // preserve nonletters
    emitter.instruction("cmp w11, #122");                                       // check the lower-case range end
    emitter.instruction("b.hi __rt_str_rot13_store");                           // preserve high bytes
    emitter.instruction("cmp w11, #109");                                       // a through m rotate forward
    emitter.instruction("b.hi __rt_str_rot13_lower_wrap");                      // n through z rotate backward
    emitter.instruction("add w11, w11, #13");                                   // move the lower-case letter forward
    emitter.instruction("b __rt_str_rot13_store");                              // write the rotated byte
    emitter.label("__rt_str_rot13_lower_wrap");
    emitter.instruction("sub w11, w11, #13");                                   // wrap the lower-case letter backward

    // -- store the byte and advance --
    emitter.label("__rt_str_rot13_store");
    emitter.instruction("strb w11, [x9], #1");                                  // store the byte and advance the destination
    emitter.instruction("sub x10, x10, #1");                                    // account for the copied byte
    emitter.instruction("b __rt_str_rot13_loop");                               // continue with the next byte

    // -- publish the result and return the string pair --
    emitter.label("__rt_str_rot13_done");
    emitter.instruction("ldr x1, [sp, #16]");                                   // return the destination start
    emitter.instruction("ldr x2, [sp, #8]");                                    // return the unchanged byte length
    emitter.instruction("bl __rt_concat_publish");                              // publish scratch-backed results
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the caller linkage
    emitter.instruction("add sp, sp, #48");                                     // release the runtime frame
    emitter.instruction("ret");                                                 // return the rotated string
}

/// Emits the same bytewise transform for the Linux x86_64 string ABI.
fn emit_str_rot13_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: str_rot13 ---");
    emitter.label_global("__rt_str_rot13");
    // -- preserve the source pair across the reservation call --
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish a stable runtime frame
    emitter.instruction("sub rsp, 48");                                         // reserve aligned source and result slots
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the input pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the input length

    // -- reserve exactly the source length before writing anything --
    emitter.instruction("mov rax, rdx");                                        // reserve exactly the source length
    emitter.instruction("call __rt_concat_reserve");                            // allocate scratch or owned storage
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the destination start

    // -- rotate one byte per iteration --
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // initialize the source cursor
    emitter.instruction("mov r9, rax");                                         // initialize the destination cursor
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // count bytes remaining

    emitter.label("__rt_str_rot13_loop_x86_64");
    emitter.instruction("test rcx, rcx");                                       // check for the end of the string
    emitter.instruction("jz __rt_str_rot13_done_x86_64");                       // stop after the final byte
    emitter.instruction("movzx eax, BYTE PTR [r8]");                            // read one unsigned PHP byte
    emitter.instruction("inc r8");                                              // advance the input cursor
    emitter.instruction("cmp eax, 65");                                         // check the upper-case range start
    emitter.instruction("jb __rt_str_rot13_lower_x86_64");                      // smaller bytes may be lower-case letters
    emitter.instruction("cmp eax, 90");                                         // check the upper-case range end
    emitter.instruction("ja __rt_str_rot13_lower_x86_64");                      // larger bytes may be lower-case letters
    emitter.instruction("cmp eax, 77");                                         // A through M rotate forward
    emitter.instruction("ja __rt_str_rot13_upper_wrap_x86_64");                 // N through Z rotate backward
    emitter.instruction("add eax, 13");                                         // move the upper-case letter forward
    emitter.instruction("jmp __rt_str_rot13_store_x86_64");                     // write the rotated byte
    emitter.label("__rt_str_rot13_upper_wrap_x86_64");
    emitter.instruction("sub eax, 13");                                         // wrap the upper-case letter backward
    emitter.instruction("jmp __rt_str_rot13_store_x86_64");                     // write the rotated byte

    // -- lower-case letters, or a byte copied unchanged --
    emitter.label("__rt_str_rot13_lower_x86_64");
    emitter.instruction("cmp eax, 97");                                         // check the lower-case range start
    emitter.instruction("jb __rt_str_rot13_store_x86_64");                      // preserve nonletters
    emitter.instruction("cmp eax, 122");                                        // check the lower-case range end
    emitter.instruction("ja __rt_str_rot13_store_x86_64");                      // preserve high bytes
    emitter.instruction("cmp eax, 109");                                        // a through m rotate forward
    emitter.instruction("ja __rt_str_rot13_lower_wrap_x86_64");                 // n through z rotate backward
    emitter.instruction("add eax, 13");                                         // move the lower-case letter forward
    emitter.instruction("jmp __rt_str_rot13_store_x86_64");                     // write the rotated byte
    emitter.label("__rt_str_rot13_lower_wrap_x86_64");
    emitter.instruction("sub eax, 13");                                         // wrap the lower-case letter backward

    // -- store the byte and advance --
    emitter.label("__rt_str_rot13_store_x86_64");
    emitter.instruction("mov BYTE PTR [r9], al");                               // store the byte
    emitter.instruction("inc r9");                                              // advance the destination cursor
    emitter.instruction("dec rcx");                                             // account for the copied byte
    emitter.instruction("jmp __rt_str_rot13_loop_x86_64");                      // continue with the next byte

    // -- publish the result and return the string pair --
    emitter.label("__rt_str_rot13_done_x86_64");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the destination start
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // return the unchanged byte length
    emitter.instruction("call __rt_concat_publish");                            // publish scratch-backed results
    emitter.instruction("leave");                                               // restore the caller frame
    emitter.instruction("ret");                                                 // return the rotated string
}
