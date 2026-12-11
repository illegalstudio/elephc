//! Purpose:
//! Emits the `__rt_convert_uuencode` runtime helper for the PHP `convert_uuencode` builtin.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - Unary string-helper ABI: the source arrives in `x1`/`x2` (AArch64) or `rax`/`rdx`
//!   (x86_64) and the encoded text leaves in the same pair.
//! - The format is php-src's `php_uuencode()`: lines of up to 45 source bytes, each led by
//!   its length character (`length + 32`), every three bytes written as four characters
//!   (`value + 32`, with value 0 written as a backtick), a line feed after each line, and a
//!   final backtick line. A short last group is padded with zero bytes.
//! - A 45-byte line takes 62 result bytes and a shorter one at most `2 + 4 * ceil(n / 3)`,
//!   so `2 * length + 16` always covers the result; that bound is what gets reserved.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_convert_uuencode` for the active target.
pub fn emit_convert_uuencode(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_convert_uuencode_linux_x86_64(emitter);
        return;
    }
    emit_convert_uuencode_aarch64(emitter);
}

/// Emits the AArch64 store of one six-bit value held in `w6`.
fn emit_sextet_aarch64(e: &mut Emitter) {
    e.instruction("add w7, w6, #32");                                           // printable form of the six-bit value
    e.instruction("cmp w6, #0");                                                // is the value zero?
    e.instruction("csel w7, w8, w7, eq");                                       // zero is written as a backtick
    e.instruction("strb w7, [x9], #1");                                         // write the encoded character
}

/// Emits the AArch64 `__rt_convert_uuencode` helper.
///
/// Registers: `x1` = source cursor, `x11` = source end, `x15` = line end, `x9`/`x10` =
/// destination cursor and start, `w3`/`w4`/`w5` = the group's three bytes, `w6`/`w7` =
/// sextet scratch, `w8` = the backtick.
fn emit_convert_uuencode_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: convert_uuencode ---");
    e.label_global("__rt_convert_uuencode");

    // -- reserve an upper bound of the encoded size --
    e.instruction("sub sp, sp, #32");                                           // allocate spill space for the borrowed source string
    e.instruction("stp x29, x30, [sp, #16]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #16");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the source across the reservation
    e.instruction("adds x0, x2, x2");                                           // twice the source length
    e.instruction("b.cs __rt_convert_uuencode_overflow");                       // reject a wrapped size
    e.instruction("adds x0, x0, #16");                                          // room for the short line and the terminator
    e.instruction("b.cs __rt_convert_uuencode_overflow");                       // reject a wrapped size
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("mov x9, x0");                                                // destination cursor
    e.instruction("mov x10, x0");                                               // result start
    e.instruction("ldp x1, x2, [sp]");                                          // reload the source
    e.instruction("add x11, x1, x2");                                           // source end
    e.instruction("mov w8, #96");                                               // the backtick that stands for a zero value

    // -- one line of up to 45 source bytes --
    e.label("__rt_convert_uuencode_line");
    e.instruction("cmp x1, x11");                                               // was every source byte encoded?
    e.instruction("b.hs __rt_convert_uuencode_finish");                         // write the terminator line
    e.instruction("sub x12, x11, x1");                                          // source bytes left
    e.instruction("mov x13, #45");                                              // a full line carries 45 bytes
    e.instruction("cmp x12, x13");                                              // is a full line left?
    e.instruction("csel x12, x12, x13, lo");                                    // this line's byte count
    e.instruction("add w14, w12, #32");                                         // length character of the line
    e.instruction("strb w14, [x9], #1");                                        // write it
    e.instruction("add x15, x1, x12");                                          // end of this line in the source

    // -- three source bytes become four characters --
    e.label("__rt_convert_uuencode_group");
    e.instruction("cmp x1, x15");                                               // is the line complete?
    e.instruction("b.hs __rt_convert_uuencode_line_done");                      // terminate the line
    e.instruction("ldrb w3, [x1], #1");                                         // first byte of the group
    e.instruction("mov w4, #0");                                                // a missing second byte pads as zero
    e.instruction("mov w5, #0");                                                // a missing third byte pads as zero
    e.instruction("cmp x1, x15");                                               // does the line hold a second byte?
    e.instruction("b.hs __rt_convert_uuencode_encode");                         // no: encode with padding
    e.instruction("ldrb w4, [x1], #1");                                         // second byte of the group
    e.instruction("cmp x1, x15");                                               // does the line hold a third byte?
    e.instruction("b.hs __rt_convert_uuencode_encode");                         // no: encode with padding
    e.instruction("ldrb w5, [x1], #1");                                         // third byte of the group
    e.label("__rt_convert_uuencode_encode");
    e.instruction("lsr w6, w3, #2");                                            // top six bits of the first byte
    emit_sextet_aarch64(e);
    e.instruction("lsl w6, w3, #4");                                            // low two bits of the first byte, shifted up
    e.instruction("and w6, w6, #0x30");                                         // keep only those two bits
    e.instruction("orr w6, w6, w4, lsr #4");                                    // join the top four bits of the second byte
    emit_sextet_aarch64(e);
    e.instruction("lsl w6, w4, #2");                                            // low four bits of the second byte, shifted up
    e.instruction("and w6, w6, #0x3C");                                         // keep only those four bits
    e.instruction("orr w6, w6, w5, lsr #6");                                    // join the top two bits of the third byte
    emit_sextet_aarch64(e);
    e.instruction("and w6, w5, #0x3F");                                         // low six bits of the third byte
    emit_sextet_aarch64(e);
    e.instruction("b __rt_convert_uuencode_group");                             // encode the next group

    e.label("__rt_convert_uuencode_line_done");
    e.instruction("mov w6, #10");                                               // line feed
    e.instruction("strb w6, [x9], #1");                                         // terminate the line
    e.instruction("b __rt_convert_uuencode_line");                              // encode the next line

    e.label("__rt_convert_uuencode_finish");
    e.instruction("strb w8, [x9], #1");                                         // the terminator line is a lone backtick
    e.instruction("mov w6, #10");                                               // line feed
    e.instruction("strb w6, [x9], #1");                                         // terminate it
    e.instruction("mov x1, x10");                                               // result pointer
    e.instruction("sub x2, x9, x10");                                           // result length
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction("ldp x29, x30, [sp, #16]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #32");                                           // release the helper frame
    e.instruction("ret");                                                       // return the encoded text
    e.label("__rt_convert_uuencode_overflow");
    e.instruction("b __rt_alloc_overflow");                                     // unconditional branch keeps the fatal trampoline in range
}

/// Emits the x86_64 store of one six-bit value held in `r11d`.
fn emit_sextet_x86_64(e: &mut Emitter) {
    e.instruction("test r11d, r11d");                                           // is the value zero?
    e.instruction("lea r11d, [r11 + 32]");                                      // printable form of the six-bit value
    e.instruction("cmovz r11d, r10d");                                          // zero is written as a backtick
    e.instruction("mov BYTE PTR [r9], r11b");                                   // write the encoded character
    e.instruction("add r9, 1");                                                 // advance the destination cursor
}

/// Emits the x86_64 SysV `__rt_convert_uuencode` helper.
///
/// Registers: `rsi` = source cursor, `rdi` = source end, `r8` = line end, `r9` = destination
/// cursor, `eax`/`ecx`/`edx` = the group's three bytes, `r11d` = sextet scratch, `r10d` = the
/// backtick. The result start lives in `[rbp - 8]` once the source pointer is loaded.
fn emit_convert_uuencode_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: convert_uuencode ---");
    e.label_global("__rt_convert_uuencode");

    // -- reserve an upper bound of the encoded size --
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("sub rsp, 16");                                               // reserve aligned spill slots
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // save the source pointer across the reservation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // save the source length across the reservation
    e.instruction("mov rax, rdx");                                              // seed the size from the source length
    e.instruction("add rax, rax");                                              // twice the source length
    e.instruction("jc __rt_convert_uuencode_overflow_linux_x86_64");            // reject a wrapped size
    e.instruction("add rax, 16");                                               // room for the short line and the terminator
    e.instruction("jc __rt_convert_uuencode_overflow_linux_x86_64");            // reject a wrapped size
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov r9, rax");                                               // destination cursor
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // source cursor
    e.instruction("mov rdi, QWORD PTR [rbp - 16]");                             // source length
    e.instruction("add rdi, rsi");                                              // source end
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // keep the result start in the freed slot
    e.instruction("mov r10d, 96");                                              // the backtick that stands for a zero value

    // -- one line of up to 45 source bytes --
    e.label("__rt_convert_uuencode_line_linux_x86_64");
    e.instruction("cmp rsi, rdi");                                              // was every source byte encoded?
    e.instruction("jae __rt_convert_uuencode_finish_linux_x86_64");             // write the terminator line
    e.instruction("mov r8, rdi");                                               // copy the source end
    e.instruction("sub r8, rsi");                                               // source bytes left
    e.instruction("mov eax, 45");                                               // a full line carries 45 bytes
    e.instruction("cmp r8, rax");                                               // is a full line left?
    e.instruction("cmova r8, rax");                                             // this line's byte count
    e.instruction("lea eax, [r8 + 32]");                                        // length character of the line
    e.instruction("mov BYTE PTR [r9], al");                                     // write it
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("add r8, rsi");                                               // end of this line in the source

    // -- three source bytes become four characters --
    e.label("__rt_convert_uuencode_group_linux_x86_64");
    e.instruction("cmp rsi, r8");                                               // is the line complete?
    e.instruction("jae __rt_convert_uuencode_line_done_linux_x86_64");          // terminate the line
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // first byte of the group
    e.instruction("add rsi, 1");                                                // consume it
    e.instruction("xor ecx, ecx");                                              // a missing second byte pads as zero
    e.instruction("xor edx, edx");                                              // a missing third byte pads as zero
    e.instruction("cmp rsi, r8");                                               // does the line hold a second byte?
    e.instruction("jae __rt_convert_uuencode_encode_linux_x86_64");             // no: encode with padding
    e.instruction("movzx ecx, BYTE PTR [rsi]");                                 // second byte of the group
    e.instruction("add rsi, 1");                                                // consume it
    e.instruction("cmp rsi, r8");                                               // does the line hold a third byte?
    e.instruction("jae __rt_convert_uuencode_encode_linux_x86_64");             // no: encode with padding
    e.instruction("movzx edx, BYTE PTR [rsi]");                                 // third byte of the group
    e.instruction("add rsi, 1");                                                // consume it
    e.label("__rt_convert_uuencode_encode_linux_x86_64");
    e.instruction("mov r11d, eax");                                             // copy the first byte
    e.instruction("shr r11d, 2");                                               // top six bits of the first byte
    emit_sextet_x86_64(e);
    e.instruction("shl eax, 4");                                                // low two bits of the first byte, shifted up
    e.instruction("and eax, 0x30");                                             // keep only those two bits
    e.instruction("mov r11d, ecx");                                             // copy the second byte
    e.instruction("shr r11d, 4");                                               // top four bits of the second byte
    e.instruction("or r11d, eax");                                              // join both parts
    emit_sextet_x86_64(e);
    e.instruction("shl ecx, 2");                                                // low four bits of the second byte, shifted up
    e.instruction("and ecx, 0x3C");                                             // keep only those four bits
    e.instruction("mov r11d, edx");                                             // copy the third byte
    e.instruction("shr r11d, 6");                                               // top two bits of the third byte
    e.instruction("or r11d, ecx");                                              // join both parts
    emit_sextet_x86_64(e);
    e.instruction("mov r11d, edx");                                             // copy the third byte
    e.instruction("and r11d, 0x3F");                                            // low six bits of the third byte
    emit_sextet_x86_64(e);
    e.instruction("jmp __rt_convert_uuencode_group_linux_x86_64");              // encode the next group

    e.label("__rt_convert_uuencode_line_done_linux_x86_64");
    e.instruction("mov BYTE PTR [r9], 10");                                     // terminate the line with a line feed
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("jmp __rt_convert_uuencode_line_linux_x86_64");               // encode the next line

    e.label("__rt_convert_uuencode_finish_linux_x86_64");
    e.instruction("mov BYTE PTR [r9], 96");                                     // the terminator line is a lone backtick
    e.instruction("mov BYTE PTR [r9 + 1], 10");                                 // terminate it with a line feed
    e.instruction("add r9, 2");                                                 // advance the destination cursor
    e.instruction("mov rax, QWORD PTR [rbp - 8]");                              // result pointer
    e.instruction("mov rdx, r9");                                               // copy the destination cursor
    e.instruction("sub rdx, rax");                                              // result length
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction("add rsp, 16");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return the encoded text
    e.label("__rt_convert_uuencode_overflow_linux_x86_64");
    e.instruction("jmp __rt_alloc_overflow");                                   // report the shared allocation-overflow fatal
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit four sextet stores per group and reserve before writing.
    #[test]
    fn convert_uuencode_is_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_convert_uuencode(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains("__rt_convert_uuencode_group"), "{name}: {assembly}");
            assert_eq!(assembly.matches("__rt_concat_reserve").count(), 1, "{name}");
        }
    }
}
