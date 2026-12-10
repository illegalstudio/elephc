//! Purpose:
//! Emits the `__rt_stripcslashes` and `__rt_quoted_printable_decode` runtime helpers for the
//! PHP `stripcslashes` and `quoted_printable_decode` builtins.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - Both follow the unary string-helper ABI: the source arrives in `x1`/`x2` (AArch64) or
//!   `rax`/`rdx` (x86_64) and the result leaves in the same pair. Neither result is longer
//!   than its source, so the source length is reserved through `__rt_concat_reserve`.
//! - `stripcslashes` follows php-src's `php_stripcslashes()`: the C escapes `\n \r \a \t \v
//!   \b \f \\`, `\x` with one or two hex digits, one to three octal digits (the value is
//!   truncated to a byte), any other escaped byte as itself, and a trailing lone backslash
//!   kept.
//! - `quoted_printable_decode` follows php-src: decoding stops at the first NUL byte, `=XX`
//!   needs both hex digits, and a soft line break is `=`, optional blanks, then CRLF, CR, LF
//!   or the end of the input. Any other `=` is copied.

use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// The single-character escapes of `stripcslashes`: escape letter and replacement byte, for
/// `\\n \\r \\a \\t \\v \\b \\f` and the escaped backslash.
const C_ESCAPES: [(u8, u8); 8] =
    [(110, 10), (114, 13), (97, 7), (116, 9), (118, 11), (98, 8), (102, 12), (92, 92)];

/// Emits `__rt_stripcslashes` and `__rt_quoted_printable_decode` for the active target.
pub fn emit_escape_decode(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stripcslashes_linux_x86_64(emitter);
        emit_quoted_printable_decode_linux_x86_64(emitter);
        return;
    }
    emit_stripcslashes_aarch64(emitter);
    emit_quoted_printable_decode_aarch64(emitter);
}

/// Emits the shared AArch64 prologue: reserve `x2` result bytes for the source in `x1`/`x2`.
///
/// Leaves `x1` = source cursor, `x11` = source end, `x9` = destination cursor and `x10` =
/// result start.
fn emit_prologue_aarch64(e: &mut Emitter) {
    e.instruction("sub sp, sp, #32");                                           // allocate spill space for the borrowed source string
    e.instruction("stp x29, x30, [sp, #16]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #16");                                          // establish the helper frame pointer
    e.instruction("stp x1, x2, [sp]");                                          // save the source pointer and length across the reservation
    e.instruction("mov x0, x2");                                                // the result is never longer than the source
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("mov x9, x0");                                                // destination cursor
    e.instruction("mov x10, x0");                                               // result start
    e.instruction("ldp x1, x2, [sp]");                                          // reload the borrowed source pointer and length
    e.instruction("add x11, x1, x2");                                           // source end
}

/// Emits the shared AArch64 epilogue: publish `[x10, x9)` and return it in `x1`/`x2`.
fn emit_epilogue_aarch64(e: &mut Emitter) {
    e.instruction("mov x1, x10");                                               // result pointer
    e.instruction("sub x2, x9, x10");                                           // result length
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction("ldp x29, x30, [sp, #16]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #32");                                           // release the helper frame
    e.instruction("ret");                                                       // return the decoded string
}

/// Emits an inline AArch64 hex-digit decode: `dst` = value of the byte in `src`.
///
/// Branches to `fail` when the byte is not `0-9`, `a-f` or `A-F`. `ok` must be a label
/// unique to this use.
fn emit_hex_value_aarch64(e: &mut Emitter, src: &str, dst: &str, fail: &str, ok: &str) {
    e.instruction(&format!("sub {dst}, {src}, #48"));                           // distance from the digit zero
    e.instruction(&format!("cmp {dst}, #9"));                                   // is it a decimal digit?
    e.instruction(&format!("b.ls {ok}"));                                       // decimal digits are their own value
    e.instruction(&format!("orr {dst}, {src}, #0x20"));                         // fold ASCII letters to lowercase
    e.instruction(&format!("sub {dst}, {dst}, #97"));                           // distance from the letter a
    e.instruction(&format!("cmp {dst}, #5"));                                   // is it within a..f?
    e.instruction(&format!("b.hi {fail}"));                                     // anything else is not a hex digit
    e.instruction(&format!("add {dst}, {dst}, #10"));                           // letters a..f are worth 10..15
    e.label(ok);
}

/// Emits the AArch64 `__rt_stripcslashes` helper.
///
/// Loop registers: `x1` = source cursor, `x11` = source end, `x9` = destination cursor,
/// `w12` = current byte, `w13` = decoded value, `w14` = digit count or second nibble,
/// `w15`/`w16` = digit scratch.
fn emit_stripcslashes_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: stripcslashes ---");
    e.label_global("__rt_stripcslashes");
    emit_prologue_aarch64(e);

    e.label("__rt_stripcslashes_loop");
    e.instruction("cmp x1, x11");                                               // has every source byte been consumed?
    e.instruction("b.hs __rt_stripcslashes_done");                              // publish the result
    e.instruction("ldrb w12, [x1], #1");                                        // load the next byte and consume it
    e.instruction("cmp w12, #92");                                              // is it a backslash?
    e.instruction("b.ne __rt_stripcslashes_copy");                              // ordinary bytes are copied
    e.instruction("cmp x1, x11");                                               // is the backslash the last byte?
    e.instruction("b.hs __rt_stripcslashes_copy");                              // a trailing backslash is kept
    e.instruction("ldrb w12, [x1]");                                            // peek at the escaped byte

    // -- single-character C escapes --
    for (letter, value) in C_ESCAPES {
        e.instruction(&format!("mov w13, #{value}"));                           // candidate replacement byte
        e.instruction(&format!("cmp w12, #{letter}"));                          // does the escape name it?
        e.instruction("b.eq __rt_stripcslashes_simple");                        // yes: emit the replacement
    }

    // -- \x followed by one or two hex digits --
    e.instruction("cmp w12, #120");                                             // is it a hex escape?
    e.instruction("b.ne __rt_stripcslashes_octal");                             // otherwise try an octal escape
    e.instruction("add x17, x1, #1");                                           // address of the first hex digit
    e.instruction("cmp x17, x11");                                              // does the source end after the x?
    e.instruction("b.hs __rt_stripcslashes_octal");                             // then the x is an ordinary escaped byte
    e.instruction("ldrb w15, [x1, #1]");                                        // load the first hex digit candidate
    emit_hex_value_aarch64(e, "w15", "w13", "__rt_stripcslashes_octal", "__rt_stripcslashes_hex1");
    e.instruction("add x1, x1, #2");                                            // consume the x and the first hex digit
    e.instruction("cmp x1, x11");                                               // is there a second digit to look at?
    e.instruction("b.hs __rt_stripcslashes_store");                             // one digit is a complete escape
    e.instruction("ldrb w15, [x1]");                                            // load the second hex digit candidate
    emit_hex_value_aarch64(e, "w15", "w14", "__rt_stripcslashes_store", "__rt_stripcslashes_hex2");
    e.instruction("orr w13, w14, w13, lsl #4");                                 // combine both nibbles
    e.instruction("add x1, x1, #1");                                            // consume the second hex digit
    e.instruction("b __rt_stripcslashes_store");                                // emit the decoded byte

    // -- one to three octal digits, or the escaped byte itself --
    e.label("__rt_stripcslashes_octal");
    e.instruction("mov w13, #0");                                               // accumulated octal value
    e.instruction("mov w14, #0");                                               // digits consumed
    e.label("__rt_stripcslashes_octal_loop");
    e.instruction("cmp x1, x11");                                               // does the source end here?
    e.instruction("b.hs __rt_stripcslashes_octal_done");                        // stop at the end of the source
    e.instruction("cmp w14, #3");                                               // were three digits consumed?
    e.instruction("b.hs __rt_stripcslashes_octal_done");                        // an octal escape has at most three
    e.instruction("ldrb w15, [x1]");                                            // load the next digit candidate
    e.instruction("sub w16, w15, #48");                                         // distance from the digit zero
    e.instruction("cmp w16, #7");                                               // is it an octal digit?
    e.instruction("b.hi __rt_stripcslashes_octal_done");                        // stop at the first non-octal byte
    e.instruction("add w13, w16, w13, lsl #3");                                 // shift the value and add the digit
    e.instruction("add w14, w14, #1");                                          // count the digit
    e.instruction("add x1, x1, #1");                                            // consume the digit
    e.instruction("b __rt_stripcslashes_octal_loop");                           // look for another digit
    e.label("__rt_stripcslashes_octal_done");
    e.instruction("cbnz w14, __rt_stripcslashes_store");                        // the byte store truncates the value to 8 bits
    e.instruction("ldrb w13, [x1], #1");                                        // any other escaped byte stands for itself
    e.instruction("b __rt_stripcslashes_store");                                // emit it

    e.label("__rt_stripcslashes_simple");
    e.instruction("add x1, x1, #1");                                            // consume the escape letter
    e.label("__rt_stripcslashes_store");
    e.instruction("strb w13, [x9], #1");                                        // write the decoded byte
    e.instruction("b __rt_stripcslashes_loop");                                 // continue with the next byte
    e.label("__rt_stripcslashes_copy");
    e.instruction("strb w12, [x9], #1");                                        // copy the byte unchanged
    e.instruction("b __rt_stripcslashes_loop");                                 // continue with the next byte

    e.label("__rt_stripcslashes_done");
    emit_epilogue_aarch64(e);
}

/// Emits the AArch64 `__rt_quoted_printable_decode` helper.
///
/// Loop registers: `x1` = source cursor, `x11` = source end, `x9` = destination cursor,
/// `w12` = current byte, `w13`/`w14` = nibbles, `x14` = soft-break lookahead cursor,
/// `w15` = lookahead byte.
fn emit_quoted_printable_decode_aarch64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: quoted_printable_decode ---");
    e.label_global("__rt_quoted_printable_decode");
    emit_prologue_aarch64(e);

    e.label("__rt_qp_decode_loop");
    e.instruction("cmp x1, x11");                                               // has every source byte been consumed?
    e.instruction("b.hs __rt_qp_decode_done");                                  // publish the result
    e.instruction("ldrb w12, [x1]");                                            // load the current byte
    e.instruction("cbz w12, __rt_qp_decode_done");                              // php-src stops at the first NUL byte
    e.instruction("cmp w12, #61");                                              // is it an equals sign?
    e.instruction("b.eq __rt_qp_decode_escape");                                // decode the escape or soft break
    e.label("__rt_qp_decode_copy");
    e.instruction("strb w12, [x9], #1");                                        // copy the byte unchanged
    e.instruction("add x1, x1, #1");                                            // consume it
    e.instruction("b __rt_qp_decode_loop");                                     // continue with the next byte

    // -- =XX with two hex digits --
    e.label("__rt_qp_decode_escape");
    e.instruction("add x17, x1, #2");                                           // address of the second hex digit
    e.instruction("cmp x17, x11");                                              // are both digits inside the source?
    e.instruction("b.hs __rt_qp_decode_soft");                                  // otherwise this can only be a soft break
    e.instruction("ldrb w15, [x1, #1]");                                        // load the first hex digit candidate
    emit_hex_value_aarch64(e, "w15", "w13", "__rt_qp_decode_soft", "__rt_qp_decode_hex1");
    e.instruction("ldrb w15, [x1, #2]");                                        // load the second hex digit candidate
    emit_hex_value_aarch64(e, "w15", "w14", "__rt_qp_decode_soft", "__rt_qp_decode_hex2");
    e.instruction("orr w13, w14, w13, lsl #4");                                 // combine both nibbles
    e.instruction("strb w13, [x9], #1");                                        // write the decoded byte
    e.instruction("add x1, x1, #3");                                            // consume the equals sign and both digits
    e.instruction("b __rt_qp_decode_loop");                                     // continue with the next byte

    // -- soft line break: `=`, optional blanks, then a line end --
    e.label("__rt_qp_decode_soft");
    e.instruction("add x14, x1, #1");                                           // lookahead cursor after the equals sign
    e.label("__rt_qp_decode_blanks");
    e.instruction("cmp x14, x11");                                              // did the lookahead reach the end?
    e.instruction("b.hs __rt_qp_decode_soft_end");                              // the end of the input closes a soft break
    e.instruction("ldrb w15, [x14]");                                           // load the lookahead byte
    e.instruction("cmp w15, #32");                                              // is it a space?
    e.instruction("b.eq __rt_qp_decode_blank");                                 // spaces are skipped
    e.instruction("cmp w15, #9");                                               // is it a tab?
    e.instruction("b.ne __rt_qp_decode_classify");                              // anything else decides the outcome
    e.label("__rt_qp_decode_blank");
    e.instruction("add x14, x14, #1");                                          // skip the blank
    e.instruction("b __rt_qp_decode_blanks");                                   // look at the next byte
    e.label("__rt_qp_decode_classify");
    e.instruction("cbz w15, __rt_qp_decode_soft_end");                          // a NUL closes a soft break like the end does
    e.instruction("cmp w15, #13");                                              // is it a carriage return?
    e.instruction("b.eq __rt_qp_decode_cr");                                    // CR or CRLF ends the line
    e.instruction("cmp w15, #10");                                              // is it a line feed?
    e.instruction("b.ne __rt_qp_decode_copy");                                  // no line end: the equals sign is literal
    e.instruction("add x1, x14, #1");                                           // drop everything through the line feed
    e.instruction("b __rt_qp_decode_loop");                                     // continue on the next line
    e.label("__rt_qp_decode_cr");
    e.instruction("add x1, x14, #1");                                           // drop everything through the carriage return
    e.instruction("cmp x1, x11");                                               // is there a byte after it?
    e.instruction("b.hs __rt_qp_decode_loop");                                  // no: the soft break is complete
    e.instruction("ldrb w15, [x1]");                                            // load the byte after the carriage return
    e.instruction("cmp w15, #10");                                              // does a line feed complete a CRLF?
    e.instruction("b.ne __rt_qp_decode_loop");                                  // no: keep that byte for the next iteration
    e.instruction("add x1, x1, #1");                                            // drop the line feed too
    e.instruction("b __rt_qp_decode_loop");                                     // continue on the next line
    e.label("__rt_qp_decode_soft_end");
    e.instruction("mov x1, x14");                                               // drop the equals sign and the blanks
    e.instruction("b __rt_qp_decode_loop");                                     // the loop stops at the end or the NUL

    e.label("__rt_qp_decode_done");
    emit_epilogue_aarch64(e);
}

/// Emits the shared x86_64 prologue: reserve `rdx` result bytes for the source in `rax`/`rdx`.
///
/// Leaves `rsi` = source cursor, `rdi` = source end, `r9` = destination cursor and `r10` =
/// result start.
fn emit_prologue_x86_64(e: &mut Emitter) {
    e.instruction("push rbp");                                                  // preserve the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish a frame base for the borrowed source string
    e.instruction("sub rsp, 16");                                               // reserve aligned spill slots for the source pointer and length
    e.instruction("mov QWORD PTR [rbp - 8], rax");                              // save the source pointer across the reservation
    e.instruction("mov QWORD PTR [rbp - 16], rdx");                             // save the source length across the reservation
    e.instruction("mov rax, rdx");                                              // the result is never longer than the source
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov r9, rax");                                               // destination cursor
    e.instruction("mov r10, rax");                                              // result start
    e.instruction("mov rsi, QWORD PTR [rbp - 8]");                              // source cursor
    e.instruction("mov rdi, QWORD PTR [rbp - 16]");                             // source length
    e.instruction("add rdi, rsi");                                              // source end
}

/// Emits the shared x86_64 epilogue: publish `[r10, r9)` and return it in `rax`/`rdx`.
fn emit_epilogue_x86_64(e: &mut Emitter) {
    e.instruction("mov rax, r10");                                              // result pointer
    e.instruction("mov rdx, r9");                                               // copy the destination cursor
    e.instruction("sub rdx, r10");                                              // result length
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction("add rsp, 16");                                               // release the spill slots
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return the decoded string
}

/// Emits an inline x86_64 hex-digit decode: `dst` = value of the byte in `src`.
///
/// Both operands are 32-bit register names. Jumps to `fail` when the byte is not `0-9`,
/// `a-f` or `A-F`. `ok` must be a label unique to this use.
fn emit_hex_value_x86_64(e: &mut Emitter, src: &str, dst: &str, fail: &str, ok: &str) {
    e.instruction(&format!("mov {dst}, {src}"));                                // copy the candidate byte
    e.instruction(&format!("sub {dst}, 48"));                                   // distance from the digit zero
    e.instruction(&format!("cmp {dst}, 9"));                                    // is it a decimal digit?
    e.instruction(&format!("jbe {ok}"));                                        // decimal digits are their own value
    e.instruction(&format!("mov {dst}, {src}"));                                // start again from the candidate byte
    e.instruction(&format!("or {dst}, 0x20"));                                  // fold ASCII letters to lowercase
    e.instruction(&format!("sub {dst}, 97"));                                   // distance from the letter a
    e.instruction(&format!("cmp {dst}, 5"));                                    // is it within a..f?
    e.instruction(&format!("ja {fail}"));                                       // anything else is not a hex digit
    e.instruction(&format!("add {dst}, 10"));                                   // letters a..f are worth 10..15
    e.label(ok);
}

/// Emits the x86_64 SysV `__rt_stripcslashes` helper.
///
/// Loop registers: `rsi` = source cursor, `rdi` = source end, `r9` = destination cursor,
/// `eax` = current byte, `ecx` = decoded value, `r8d` = digit count or second nibble,
/// `edx`/`r11d` = digit scratch.
fn emit_stripcslashes_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: stripcslashes ---");
    e.label_global("__rt_stripcslashes");
    emit_prologue_x86_64(e);

    e.label("__rt_stripcslashes_loop_linux_x86_64");
    e.instruction("cmp rsi, rdi");                                              // has every source byte been consumed?
    e.instruction("jae __rt_stripcslashes_done_linux_x86_64");                  // publish the result
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // load the next byte
    e.instruction("add rsi, 1");                                                // consume it
    e.instruction("cmp eax, 92");                                               // is it a backslash?
    e.instruction("jne __rt_stripcslashes_copy_linux_x86_64");                  // ordinary bytes are copied
    e.instruction("cmp rsi, rdi");                                              // is the backslash the last byte?
    e.instruction("jae __rt_stripcslashes_copy_linux_x86_64");                  // a trailing backslash is kept
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // peek at the escaped byte

    // -- single-character C escapes --
    for (letter, value) in C_ESCAPES {
        e.instruction(&format!("mov ecx, {value}"));                            // candidate replacement byte
        e.instruction(&format!("cmp eax, {letter}"));                           // does the escape name it?
        e.instruction("je __rt_stripcslashes_simple_linux_x86_64");             // yes: emit the replacement
    }

    // -- \x followed by one or two hex digits --
    e.instruction("cmp eax, 120");                                              // is it a hex escape?
    e.instruction("jne __rt_stripcslashes_octal_linux_x86_64");                 // otherwise try an octal escape
    e.instruction("lea rdx, [rsi + 1]");                                        // address of the first hex digit
    e.instruction("cmp rdx, rdi");                                              // does the source end after the x?
    e.instruction("jae __rt_stripcslashes_octal_linux_x86_64");                 // then the x is an ordinary escaped byte
    e.instruction("movzx edx, BYTE PTR [rsi + 1]");                             // load the first hex digit candidate
    emit_hex_value_x86_64(e, "edx", "ecx", "__rt_stripcslashes_octal_linux_x86_64", "__rt_stripcslashes_hex1_linux_x86_64");
    e.instruction("add rsi, 2");                                                // consume the x and the first hex digit
    e.instruction("cmp rsi, rdi");                                              // is there a second digit to look at?
    e.instruction("jae __rt_stripcslashes_store_linux_x86_64");                 // one digit is a complete escape
    e.instruction("movzx edx, BYTE PTR [rsi]");                                 // load the second hex digit candidate
    emit_hex_value_x86_64(e, "edx", "r8d", "__rt_stripcslashes_store_linux_x86_64", "__rt_stripcslashes_hex2_linux_x86_64");
    e.instruction("shl ecx, 4");                                                // make room for the low nibble
    e.instruction("or ecx, r8d");                                               // combine both nibbles
    e.instruction("add rsi, 1");                                                // consume the second hex digit
    e.instruction("jmp __rt_stripcslashes_store_linux_x86_64");                 // emit the decoded byte

    // -- one to three octal digits, or the escaped byte itself --
    e.label("__rt_stripcslashes_octal_linux_x86_64");
    e.instruction("xor ecx, ecx");                                              // accumulated octal value
    e.instruction("xor r8d, r8d");                                              // digits consumed
    e.label("__rt_stripcslashes_octal_loop_linux_x86_64");
    e.instruction("cmp rsi, rdi");                                              // does the source end here?
    e.instruction("jae __rt_stripcslashes_octal_done_linux_x86_64");            // stop at the end of the source
    e.instruction("cmp r8d, 3");                                                // were three digits consumed?
    e.instruction("jae __rt_stripcslashes_octal_done_linux_x86_64");            // an octal escape has at most three
    e.instruction("movzx edx, BYTE PTR [rsi]");                                 // load the next digit candidate
    e.instruction("sub edx, 48");                                               // distance from the digit zero
    e.instruction("cmp edx, 7");                                                // is it an octal digit?
    e.instruction("ja __rt_stripcslashes_octal_done_linux_x86_64");             // stop at the first non-octal byte
    e.instruction("lea ecx, [rdx + rcx * 8]");                                  // shift the value and add the digit
    e.instruction("add r8d, 1");                                                // count the digit
    e.instruction("add rsi, 1");                                                // consume the digit
    e.instruction("jmp __rt_stripcslashes_octal_loop_linux_x86_64");            // look for another digit
    e.label("__rt_stripcslashes_octal_done_linux_x86_64");
    e.instruction("test r8d, r8d");                                             // was any octal digit consumed?
    e.instruction("jnz __rt_stripcslashes_store_linux_x86_64");                 // the byte store truncates the value to 8 bits
    e.instruction("movzx ecx, BYTE PTR [rsi]");                                 // any other escaped byte stands for itself
    e.instruction("add rsi, 1");                                                // consume it
    e.instruction("jmp __rt_stripcslashes_store_linux_x86_64");                 // emit it

    e.label("__rt_stripcslashes_simple_linux_x86_64");
    e.instruction("add rsi, 1");                                                // consume the escape letter
    e.label("__rt_stripcslashes_store_linux_x86_64");
    e.instruction("mov BYTE PTR [r9], cl");                                     // write the decoded byte
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("jmp __rt_stripcslashes_loop_linux_x86_64");                  // continue with the next byte
    e.label("__rt_stripcslashes_copy_linux_x86_64");
    e.instruction("mov BYTE PTR [r9], al");                                     // copy the byte unchanged
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("jmp __rt_stripcslashes_loop_linux_x86_64");                  // continue with the next byte

    e.label("__rt_stripcslashes_done_linux_x86_64");
    emit_epilogue_x86_64(e);
}

/// Emits the x86_64 SysV `__rt_quoted_printable_decode` helper.
///
/// Loop registers: `rsi` = source cursor, `rdi` = source end, `r9` = destination cursor,
/// `eax` = current byte, `ecx`/`r8d` = nibbles, `r11` = soft-break lookahead cursor,
/// `edx` = lookahead byte.
fn emit_quoted_printable_decode_linux_x86_64(e: &mut Emitter) {
    e.blank();
    e.comment("--- runtime: quoted_printable_decode ---");
    e.label_global("__rt_quoted_printable_decode");
    emit_prologue_x86_64(e);

    e.label("__rt_qp_decode_loop_linux_x86_64");
    e.instruction("cmp rsi, rdi");                                              // has every source byte been consumed?
    e.instruction("jae __rt_qp_decode_done_linux_x86_64");                      // publish the result
    e.instruction("movzx eax, BYTE PTR [rsi]");                                 // load the current byte
    e.instruction("test eax, eax");                                             // php-src stops at the first NUL byte
    e.instruction("jz __rt_qp_decode_done_linux_x86_64");                       // publish what was decoded so far
    e.instruction("cmp eax, 61");                                               // is it an equals sign?
    e.instruction("je __rt_qp_decode_escape_linux_x86_64");                     // decode the escape or soft break
    e.label("__rt_qp_decode_copy_linux_x86_64");
    e.instruction("mov BYTE PTR [r9], al");                                     // copy the byte unchanged
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("add rsi, 1");                                                // consume it
    e.instruction("jmp __rt_qp_decode_loop_linux_x86_64");                      // continue with the next byte

    // -- =XX with two hex digits --
    e.label("__rt_qp_decode_escape_linux_x86_64");
    e.instruction("lea rdx, [rsi + 2]");                                        // address of the second hex digit
    e.instruction("cmp rdx, rdi");                                              // are both digits inside the source?
    e.instruction("jae __rt_qp_decode_soft_linux_x86_64");                      // otherwise this can only be a soft break
    e.instruction("movzx edx, BYTE PTR [rsi + 1]");                             // load the first hex digit candidate
    emit_hex_value_x86_64(e, "edx", "ecx", "__rt_qp_decode_soft_linux_x86_64", "__rt_qp_decode_hex1_linux_x86_64");
    e.instruction("movzx edx, BYTE PTR [rsi + 2]");                             // load the second hex digit candidate
    emit_hex_value_x86_64(e, "edx", "r8d", "__rt_qp_decode_soft_linux_x86_64", "__rt_qp_decode_hex2_linux_x86_64");
    e.instruction("shl ecx, 4");                                                // make room for the low nibble
    e.instruction("or ecx, r8d");                                               // combine both nibbles
    e.instruction("mov BYTE PTR [r9], cl");                                     // write the decoded byte
    e.instruction("add r9, 1");                                                 // advance the destination cursor
    e.instruction("add rsi, 3");                                                // consume the equals sign and both digits
    e.instruction("jmp __rt_qp_decode_loop_linux_x86_64");                      // continue with the next byte

    // -- soft line break: `=`, optional blanks, then a line end --
    e.label("__rt_qp_decode_soft_linux_x86_64");
    e.instruction("lea r11, [rsi + 1]");                                        // lookahead cursor after the equals sign
    e.label("__rt_qp_decode_blanks_linux_x86_64");
    e.instruction("cmp r11, rdi");                                              // did the lookahead reach the end?
    e.instruction("jae __rt_qp_decode_soft_end_linux_x86_64");                  // the end of the input closes a soft break
    e.instruction("movzx edx, BYTE PTR [r11]");                                 // load the lookahead byte
    e.instruction("cmp edx, 32");                                               // is it a space?
    e.instruction("je __rt_qp_decode_blank_linux_x86_64");                      // spaces are skipped
    e.instruction("cmp edx, 9");                                                // is it a tab?
    e.instruction("jne __rt_qp_decode_classify_linux_x86_64");                  // anything else decides the outcome
    e.label("__rt_qp_decode_blank_linux_x86_64");
    e.instruction("add r11, 1");                                                // skip the blank
    e.instruction("jmp __rt_qp_decode_blanks_linux_x86_64");                    // look at the next byte
    e.label("__rt_qp_decode_classify_linux_x86_64");
    e.instruction("test edx, edx");                                             // a NUL closes a soft break like the end does
    e.instruction("jz __rt_qp_decode_soft_end_linux_x86_64");                   // drop the equals sign and the blanks
    e.instruction("cmp edx, 13");                                               // is it a carriage return?
    e.instruction("je __rt_qp_decode_cr_linux_x86_64");                         // CR or CRLF ends the line
    e.instruction("cmp edx, 10");                                               // is it a line feed?
    e.instruction("jne __rt_qp_decode_copy_linux_x86_64");                      // no line end: the equals sign is literal
    e.instruction("lea rsi, [r11 + 1]");                                        // drop everything through the line feed
    e.instruction("jmp __rt_qp_decode_loop_linux_x86_64");                      // continue on the next line
    e.label("__rt_qp_decode_cr_linux_x86_64");
    e.instruction("lea rsi, [r11 + 1]");                                        // drop everything through the carriage return
    e.instruction("cmp rsi, rdi");                                              // is there a byte after it?
    e.instruction("jae __rt_qp_decode_loop_linux_x86_64");                      // no: the soft break is complete
    e.instruction("cmp BYTE PTR [rsi], 10");                                    // does a line feed complete a CRLF?
    e.instruction("jne __rt_qp_decode_loop_linux_x86_64");                      // no: keep that byte for the next iteration
    e.instruction("add rsi, 1");                                                // drop the line feed too
    e.instruction("jmp __rt_qp_decode_loop_linux_x86_64");                      // continue on the next line
    e.label("__rt_qp_decode_soft_end_linux_x86_64");
    e.instruction("mov rsi, r11");                                              // drop the equals sign and the blanks
    e.instruction("jmp __rt_qp_decode_loop_linux_x86_64");                      // the loop stops at the end or the NUL

    e.label("__rt_qp_decode_done_linux_x86_64");
    emit_epilogue_x86_64(e);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies both targets emit both helpers with unique hex-decode labels.
    #[test]
    fn escape_decode_helpers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_escape_decode(&mut emitter);
            let assembly = emitter.output();
            for label in ["__rt_stripcslashes", "__rt_quoted_printable_decode", "__rt_qp_decode_hex2"] {
                assert!(assembly.contains(label), "{name}: missing {label}");
            }
            assert_eq!(assembly.matches("__rt_concat_reserve").count(), 2, "{name}");
        }
    }
}
