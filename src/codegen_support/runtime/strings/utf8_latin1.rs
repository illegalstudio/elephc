//! Purpose:
//! Emits the `__rt_utf8_encode` and `__rt_utf8_decode` runtime helpers for the PHP
//! `utf8_encode` and `utf8_decode` builtins (ISO-8859-1 to UTF-8 and back).
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - Both follow the unary string-helper ABI: the source arrives in `x1`/`x2` (AArch64) or
//!   `rax`/`rdx` (x86_64) and the result leaves in the same pair.
//! - Results are reserved through `__rt_concat_reserve` (twice the source for the encoder,
//!   the source length for the decoder) and published with the written length.
//! - The decoder follows php-src's `get_next_char()`: an illegal sequence becomes one `?`
//!   and consumes the lead byte plus the following bytes, up to the expected count, that
//!   cannot themselves start a character. A well-formed character above U+00FF is `?` too.
//!   Only a two-byte sequence led by 0xC2 or 0xC3 can therefore produce a byte.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Emits `__rt_utf8_encode` and `__rt_utf8_decode` for the active target.
pub fn emit_utf8_latin1(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_utf8_encode_linux_x86_64(emitter);
        emit_utf8_decode_linux_x86_64(emitter);
        return;
    }
    emit_utf8_encode_aarch64(emitter);
    emit_utf8_decode_aarch64(emitter);
}

/// Emits the AArch64 `__rt_utf8_encode` helper.
fn emit_utf8_encode_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: utf8_encode ---");
    e.label_global("__rt_utf8_encode");

    // -- reserve two result bytes per source byte --
    e.instruction("sub sp, sp, #32");                                           // allocate spill space for the borrowed source string
    e.instruction("stp x29, x30, [sp, #16]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #16");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the source pointer and length across the reservation
    e.instruction("adds x0, x2, x2");                                           // every source byte encodes to at most two bytes
    e.instruction("b.cs __rt_utf8_encode_overflow");                            // reject a wrapped size instead of reserving too little
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("mov x9, x0");                                                // destination cursor
    e.instruction("mov x10, x0");                                               // result start
    e.instruction("ldp x1, x2, [sp]");                                          // reload the borrowed source pointer and length
    e.instruction("add x11, x1, x2");                                           // source end

    // -- encode each ISO-8859-1 byte --
    e.label("__rt_utf8_encode_loop");
    e.instruction("cmp x1, x11");                                               // has every source byte been encoded?
    e.instruction("b.hs __rt_utf8_encode_done");                                // publish the result
    e.instruction("ldrb w12, [x1], #1");                                        // load the next source byte and advance
    e.instruction("cmp w12, #0x80");                                            // is it outside ASCII?
    e.instruction("b.hs __rt_utf8_encode_wide");                                // bytes 0x80..0xFF take two UTF-8 bytes
    e.instruction("strb w12, [x9], #1");                                        // ASCII is copied unchanged
    e.instruction("b __rt_utf8_encode_loop");                                   // continue with the next byte
    e.label("__rt_utf8_encode_wide");
    e.instruction("lsr w13, w12, #6");                                          // top two bits of the code point
    e.instruction("orr w13, w13, #0xC0");                                       // build the two-byte lead
    e.instruction("strb w13, [x9], #1");                                        // write the lead byte
    e.instruction("and w12, w12, #0x3F");                                       // low six bits of the code point
    e.instruction("orr w12, w12, #0x80");                                       // build the continuation byte
    e.instruction("strb w12, [x9], #1");                                        // write the continuation byte
    e.instruction("b __rt_utf8_encode_loop");                                   // continue with the next byte

    e.label("__rt_utf8_encode_done");
    e.instruction("mov x1, x10");                                               // result pointer
    e.instruction("sub x2, x9, x10");                                           // result length
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction("ldp x29, x30, [sp, #16]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #32");                                           // release the helper frame
    e.instruction("ret");                                                       // return the encoded string
    e.label("__rt_utf8_encode_overflow");
    e.instruction("b __rt_alloc_overflow");                                     // unconditional branch keeps the fatal trampoline in range
}

/// Emits the AArch64 `__rt_utf8_decode` helper.
///
/// Loop registers: `x1` = source cursor, `x11` = source end, `x9` = destination cursor,
/// `w12` = lead byte, `w13` = expected continuation count, `x14` = consumed sequence length,
/// `w15` = continuation bytes seen, `w16`/`x17` = next byte and its address.
fn emit_utf8_decode_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: utf8_decode ---");
    e.label_global("__rt_utf8_decode");

    // -- reserve one result byte per source byte --
    e.instruction("sub sp, sp, #32");                                           // allocate spill space for the borrowed source string
    e.instruction("stp x29, x30, [sp, #16]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #16");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the source pointer and length across the reservation
    e.instruction("mov x0, x2");                                                // the decoded string is never longer than the source
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("mov x9, x0");                                                // destination cursor
    e.instruction("mov x10, x0");                                               // result start
    e.instruction("ldp x1, x2, [sp]");                                          // reload the borrowed source pointer and length
    e.instruction("add x11, x1, x2");                                           // source end

    e.label("__rt_utf8_decode_loop");
    e.instruction("cmp x1, x11");                                               // has every source byte been consumed?
    e.instruction("b.hs __rt_utf8_decode_done");                                // publish the result
    e.instruction("ldrb w12, [x1]");                                            // load the lead byte
    e.instruction("cmp w12, #0x80");                                            // is it outside ASCII?
    e.instruction("b.hs __rt_utf8_decode_multi");                               // decode a multi-byte sequence
    e.instruction("strb w12, [x9], #1");                                        // ASCII is copied unchanged
    e.instruction("add x1, x1, #1");                                            // consume the ASCII byte
    e.instruction("b __rt_utf8_decode_loop");                                   // continue with the next character

    // -- classify the lead byte: how many continuation bytes does it announce? --
    e.label("__rt_utf8_decode_multi");
    e.instruction("mov w13, #0");                                               // 0x80..0xC1 and 0xF5..0xFF cannot start a character
    e.instruction("cmp w12, #0xC2");                                            // below the first valid lead byte?
    e.instruction("b.lo __rt_utf8_decode_scan_setup");                          // an invalid lead announces nothing
    e.instruction("cmp w12, #0xF4");                                            // above the last valid lead byte?
    e.instruction("b.hi __rt_utf8_decode_scan_setup");                          // an invalid lead announces nothing
    e.instruction("mov w13, #1");                                               // 0xC2..0xDF announce one continuation byte
    e.instruction("cmp w12, #0xE0");                                            // is it a two-byte lead?
    e.instruction("b.lo __rt_utf8_decode_scan_setup");                          // keep one continuation byte
    e.instruction("mov w13, #2");                                               // 0xE0..0xEF announce two continuation bytes
    e.instruction("cmp w12, #0xF0");                                            // is it a three-byte lead?
    e.instruction("b.lo __rt_utf8_decode_scan_setup");                          // keep two continuation bytes
    e.instruction("mov w13, #3");                                               // 0xF0..0xF4 announce three continuation bytes

    // -- measure the sequence: following bytes that cannot start a character --
    e.label("__rt_utf8_decode_scan_setup");
    e.instruction("mov x14, #1");                                               // the lead byte is always consumed
    e.instruction("mov w15, #0");                                               // no continuation byte seen yet
    e.label("__rt_utf8_decode_scan");
    e.instruction("cmp x14, x13");                                              // were all announced bytes inspected?
    e.instruction("b.hi __rt_utf8_decode_scan_done");                           // the sequence is fully measured
    e.instruction("add x17, x1, x14");                                          // address of the next candidate byte
    e.instruction("cmp x17, x11");                                              // does the source end here?
    e.instruction("b.hs __rt_utf8_decode_scan_done");                           // a truncated sequence stops at the end
    e.instruction("ldrb w16, [x17]");                                           // load the candidate byte
    e.instruction("cmp w16, #0x80");                                            // ASCII starts a new character
    e.instruction("b.lo __rt_utf8_decode_scan_done");                           // leave it for the next iteration
    e.instruction("cmp w16, #0xC2");                                            // 0x80..0xC1 cannot start a character
    e.instruction("b.lo __rt_utf8_decode_scan_take");                           // so the sequence swallows it
    e.instruction("cmp w16, #0xF4");                                            // 0xC2..0xF4 starts a new character
    e.instruction("b.ls __rt_utf8_decode_scan_done");                           // leave it for the next iteration
    e.label("__rt_utf8_decode_scan_take");
    e.instruction("add x14, x14, #1");                                          // the sequence swallows this byte
    e.instruction("cmp w16, #0xBF");                                            // is it a real continuation byte?
    e.instruction("b.hi __rt_utf8_decode_scan");                                // 0xC0, 0xC1 and 0xF5..0xFF are swallowed but invalid
    e.instruction("add w15, w15, #1");                                          // count the continuation byte
    e.instruction("b __rt_utf8_decode_scan");                                   // inspect the next announced byte

    // -- emit the ISO-8859-1 byte, or `?` for anything that does not fit --
    e.label("__rt_utf8_decode_scan_done");
    e.instruction("mov w16, #63");                                              // default to `?`
    e.instruction("cmp w13, #1");                                               // only two-byte sequences can stay below U+0100
    e.instruction("b.ne __rt_utf8_decode_emit");                                // longer or invalid sequences become `?`
    e.instruction("cmp w15, #1");                                               // was the continuation byte present and valid?
    e.instruction("b.ne __rt_utf8_decode_emit");                                // an incomplete sequence becomes `?`
    e.instruction("cmp w12, #0xC3");                                            // leads above 0xC3 encode U+0100 and beyond
    e.instruction("b.hi __rt_utf8_decode_emit");                                // those do not fit ISO-8859-1
    e.instruction("ldrb w16, [x1, #1]");                                        // reload the continuation byte
    e.instruction("and w16, w16, #0x3F");                                       // keep its six payload bits
    e.instruction("and w17, w12, #0x3");                                        // keep the two payload bits of a 0xC2/0xC3 lead
    e.instruction("orr w16, w16, w17, lsl #6");                                 // assemble the code point U+0080..U+00FF
    e.label("__rt_utf8_decode_emit");
    e.instruction("strb w16, [x9], #1");                                        // write the decoded byte
    e.instruction("add x1, x1, x14");                                           // consume the whole sequence
    e.instruction("b __rt_utf8_decode_loop");                                   // continue with the next character

    e.label("__rt_utf8_decode_done");
    e.instruction("mov x1, x10");                                               // result pointer
    e.instruction("sub x2, x9, x10");                                           // result length
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction("ldp x29, x30, [sp, #16]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #32");                                           // release the helper frame
    e.instruction("ret");                                                       // return the decoded string
}

/// Emits the x86_64 SysV `__rt_utf8_encode` helper.
fn emit_utf8_encode_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: utf8_encode ---");
    e.label_global("__rt_utf8_encode");

    // -- reserve two result bytes per source byte --
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish a frame base for the borrowed source string
    e.instruction("sub rsp, 16");                                               // reserve aligned spill slots for the source pointer and length
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // save the source pointer across the reservation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // save the source length across the reservation
    e.instruction("mov rax, rdx");                                              // seed the result size from the source length
    e.instruction("add rax, rax");                                              // every source byte encodes to at most two bytes
    e.instruction("jc __rt_utf8_encode_overflow_linux_x86_64");                 // reject a wrapped size instead of reserving too little
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov r9, rax");                                               // destination cursor
    e.instruction("mov r10, rax");                                              // result start
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // source cursor
    e.instruction("mov rdi, QWORD PTR [rbp - 16]");                             // source length
    e.instruction("add rdi, rsi");                                              // source end

    // -- encode each ISO-8859-1 byte --
    e.label("__rt_utf8_encode_loop_linux_x86_64");
    e.instruction("cmp rsi, rdi");                                              // has every source byte been encoded?
    e.instruction("jae __rt_utf8_encode_done_linux_x86_64");                    // publish the result
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // load the next source byte
    e.instruction("add rsi, 1");                                                // advance the source cursor
    e.instruction("cmp eax, 0x80");                                             // is it outside ASCII?
    e.instruction("jae __rt_utf8_encode_wide_linux_x86_64");                    // bytes 0x80..0xFF take two UTF-8 bytes
    e.instruction("mov BYTE PTR [r9], al");                                     // ASCII is copied unchanged
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("jmp __rt_utf8_encode_loop_linux_x86_64");                    // continue with the next byte
    e.label("__rt_utf8_encode_wide_linux_x86_64");
    e.instruction("mov ecx, eax");                                              // copy the code point for the lead byte
    e.instruction("shr ecx, 6");                                                // top two bits of the code point
    e.instruction("or ecx, 0xC0");                                              // build the two-byte lead
    e.instruction("mov BYTE PTR [r9], cl");                                     // write the lead byte
    e.instruction("and eax, 0x3F");                                             // low six bits of the code point
    e.instruction("or eax, 0x80");                                              // build the continuation byte
    e.instruction("mov BYTE PTR [r9 + 1], al");                                 // write the continuation byte
    e.instruction("add r9, 2");                                                 // advance the destination cursor
    e.instruction("jmp __rt_utf8_encode_loop_linux_x86_64");                    // continue with the next byte

    e.label("__rt_utf8_encode_done_linux_x86_64");
    e.instruction("mov rax, r10");                                              // result pointer
    e.instruction("mov rdx, r9");                                               // copy the destination cursor
    e.instruction("sub rdx, r10");                                              // result length
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction("add rsp, 16");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return the encoded string
    e.label("__rt_utf8_encode_overflow_linux_x86_64");
    e.instruction("jmp __rt_alloc_overflow");                                   // report the shared allocation-overflow fatal
}

/// Emits the x86_64 SysV `__rt_utf8_decode` helper.
///
/// Loop registers: `rsi` = source cursor, `rdi` = source end, `r9` = destination cursor,
/// `eax` = lead byte, `rcx` = expected continuation count, `r8` = consumed sequence length,
/// `r11d` = continuation bytes seen, `rdx` = next byte address, then the byte itself.
fn emit_utf8_decode_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: utf8_decode ---");
    e.label_global("__rt_utf8_decode");

    // -- reserve one result byte per source byte --
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish a frame base for the borrowed source string
    e.instruction("sub rsp, 16");                                               // reserve aligned spill slots for the source pointer and length
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // save the source pointer across the reservation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // save the source length across the reservation
    e.instruction("mov rax, rdx");                                              // the decoded string is never longer than the source
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov r9, rax");                                               // destination cursor
    e.instruction("mov r10, rax");                                              // result start
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // source cursor
    e.instruction("mov rdi, QWORD PTR [rbp - 16]");                             // source length
    e.instruction("add rdi, rsi");                                              // source end

    e.label("__rt_utf8_decode_loop_linux_x86_64");
    e.instruction("cmp rsi, rdi");                                              // has every source byte been consumed?
    e.instruction("jae __rt_utf8_decode_done_linux_x86_64");                    // publish the result
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // load the lead byte
    e.instruction("cmp eax, 0x80");                                             // is it outside ASCII?
    e.instruction("jae __rt_utf8_decode_multi_linux_x86_64");                   // decode a multi-byte sequence
    e.instruction("mov BYTE PTR [r9], al");                                     // ASCII is copied unchanged
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("add rsi, 1");                                                // consume the ASCII byte
    e.instruction("jmp __rt_utf8_decode_loop_linux_x86_64");                    // continue with the next character

    // -- classify the lead byte: how many continuation bytes does it announce? --
    e.label("__rt_utf8_decode_multi_linux_x86_64");
    e.instruction("xor ecx, ecx");                                              // 0x80..0xC1 and 0xF5..0xFF cannot start a character
    e.instruction("cmp eax, 0xC2");                                             // below the first valid lead byte?
    e.instruction("jb __rt_utf8_decode_scan_setup_linux_x86_64");               // an invalid lead announces nothing
    e.instruction("cmp eax, 0xF4");                                             // above the last valid lead byte?
    e.instruction("ja __rt_utf8_decode_scan_setup_linux_x86_64");               // an invalid lead announces nothing
    e.instruction("mov ecx, 1");                                                // 0xC2..0xDF announce one continuation byte
    e.instruction("cmp eax, 0xE0");                                             // is it a two-byte lead?
    e.instruction("jb __rt_utf8_decode_scan_setup_linux_x86_64");               // keep one continuation byte
    e.instruction("mov ecx, 2");                                                // 0xE0..0xEF announce two continuation bytes
    e.instruction("cmp eax, 0xF0");                                             // is it a three-byte lead?
    e.instruction("jb __rt_utf8_decode_scan_setup_linux_x86_64");               // keep two continuation bytes
    e.instruction("mov ecx, 3");                                                // 0xF0..0xF4 announce three continuation bytes

    // -- measure the sequence: following bytes that cannot start a character --
    e.label("__rt_utf8_decode_scan_setup_linux_x86_64");
    e.instruction("mov r8d, 1");                                                // the lead byte is always consumed
    e.instruction("xor r11d, r11d");                                            // no continuation byte seen yet
    e.label("__rt_utf8_decode_scan_linux_x86_64");
    e.instruction("cmp r8, rcx");                                               // were all announced bytes inspected?
    e.instruction("ja __rt_utf8_decode_scan_done_linux_x86_64");                // the sequence is fully measured
    e.instruction("lea rdx, [rsi + r8]");                                       // address of the next candidate byte
    e.instruction("cmp rdx, rdi");                                              // does the source end here?
    e.instruction("jae __rt_utf8_decode_scan_done_linux_x86_64");               // a truncated sequence stops at the end
    e.instruction("movzx edx, BYTE PTR [rdx]");                                 // load the candidate byte
    e.instruction("cmp edx, 0x80");                                             // ASCII starts a new character
    e.instruction("jb __rt_utf8_decode_scan_done_linux_x86_64");                // leave it for the next iteration
    e.instruction("cmp edx, 0xC2");                                             // 0x80..0xC1 cannot start a character
    e.instruction("jb __rt_utf8_decode_scan_take_linux_x86_64");                // so the sequence swallows it
    e.instruction("cmp edx, 0xF4");                                             // 0xC2..0xF4 starts a new character
    e.instruction("jbe __rt_utf8_decode_scan_done_linux_x86_64");               // leave it for the next iteration
    e.label("__rt_utf8_decode_scan_take_linux_x86_64");
    e.instruction("add r8, 1");                                                 // the sequence swallows this byte
    e.instruction("cmp edx, 0xBF");                                             // is it a real continuation byte?
    e.instruction("ja __rt_utf8_decode_scan_linux_x86_64");                     // 0xC0, 0xC1 and 0xF5..0xFF are swallowed but invalid
    e.instruction("add r11d, 1");                                               // count the continuation byte
    e.instruction("jmp __rt_utf8_decode_scan_linux_x86_64");                    // inspect the next announced byte

    // -- emit the ISO-8859-1 byte, or `?` for anything that does not fit --
    e.label("__rt_utf8_decode_scan_done_linux_x86_64");
    e.instruction("mov edx, 63");                                               // default to `?`
    e.instruction("cmp ecx, 1");                                                // only two-byte sequences can stay below U+0100
    e.instruction("jne __rt_utf8_decode_emit_linux_x86_64");                    // longer or invalid sequences become `?`
    e.instruction("cmp r11d, 1");                                               // was the continuation byte present and valid?
    e.instruction("jne __rt_utf8_decode_emit_linux_x86_64");                    // an incomplete sequence becomes `?`
    e.instruction("cmp eax, 0xC3");                                             // leads above 0xC3 encode U+0100 and beyond
    e.instruction("ja __rt_utf8_decode_emit_linux_x86_64");                     // those do not fit ISO-8859-1
    e.instruction("movzx edx, BYTE PTR [rsi + 1]");                             // reload the continuation byte
    e.instruction("and edx, 0x3F");                                             // keep its six payload bits
    e.instruction("and eax, 3");                                                // keep the two payload bits of a 0xC2/0xC3 lead
    e.instruction("shl eax, 6");                                                // move them above the continuation payload
    e.instruction("or edx, eax");                                               // assemble the code point U+0080..U+00FF
    e.label("__rt_utf8_decode_emit_linux_x86_64");
    e.instruction("mov BYTE PTR [r9], dl");                                     // write the decoded byte
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("add rsi, r8");                                               // consume the whole sequence
    e.instruction("jmp __rt_utf8_decode_loop_linux_x86_64");                    // continue with the next character

    e.label("__rt_utf8_decode_done_linux_x86_64");
    e.instruction("mov rax, r10");                                              // result pointer
    e.instruction("mov rdx, r9");                                               // copy the destination cursor
    e.instruction("sub rdx, r10");                                              // result length
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction("add rsp, 16");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return the decoded string
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit both helpers and reserve their result before writing.
    #[test]
    fn utf8_latin1_helpers_reserve_and_publish_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_utf8_latin1(&mut emitter);
            let assembly = emitter.output();
            for label in ["__rt_utf8_encode", "__rt_utf8_decode"] {
                assert!(assembly.contains(label), "{name}: missing {label}");
            }
            assert_eq!(assembly.matches("__rt_concat_reserve").count(), 2, "{name}");
            assert_eq!(assembly.matches("__rt_concat_publish").count(), 2, "{name}");
        }
    }
}
