//! Purpose:
//! Emits the `__rt_preg_quote` runtime helper for PHP's `preg_quote()`: prefixes every
//! regular-expression metacharacter in a byte string with a single backslash, escapes the
//! first byte of an optional delimiter the same way, and renders NUL bytes as `\000`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` through the strings module.
//!
//! Key details:
//! - The escaped set is php-src's `preg_quote` switch verbatim: `.` `\` `+` `*` `?` `[` `^`
//!   `]` `$` `(` `)` `{` `}` `=` `!` `<` `>` `|` `:` `-` `#`. Membership is two 64-bit
//!   bitmap tests: the set lives in the ASCII windows `33..=63` and `91..=125`, so
//!   `byte - 33` indexes `PREG_QUOTE_LOW_MASK` and `byte - 91` indexes
//!   `PREG_QUOTE_HIGH_MASK`; any byte outside both windows skips the tests.
//! - The switch order is php-src's: metacharacters first, then NUL (written as the four
//!   bytes `\000`), then the delimiter byte. A delimiter that is itself a metacharacter or
//!   NUL therefore never double-escapes, and a zero delimiter length (absent, `null`, or
//!   empty string) escapes nothing extra because the NUL case already owns byte zero.
//! - The worst case is four output bytes per input byte (a NUL), so `4 * len` is reserved
//!   through `__rt_concat_reserve` before the first store and the ACTUAL written length is
//!   handed to `__rt_concat_publish`. Over-reserving is safe; writing past the reservation
//!   is not. Both supported architectures share the same contract.

use crate::codegen_support::abi;
use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Bitmap of the metacharacters in the low ASCII window, indexed by `byte - 33`.
///
/// Bit `n` is set when the character `33 + n` must be prefixed with a backslash, covering
/// `!`(33) `#`(35) `$`(36) `(`(40) `)`(41) `*`(42) `+`(43) `-`(45) `.`(46) `:`(58) `<`(60)
/// `=`(61) `>`(62) `?`(63). The window is 31 characters wide, so it fits one 64-bit register.
const PREG_QUOTE_LOW_MASK: i64 = 0x7A00_378D;

/// First byte covered by `PREG_QUOTE_LOW_MASK`; bytes below it are never in the low window.
const PREG_QUOTE_LOW_START: u32 = 33;

/// Width of the low window in characters; `byte - 33` must stay below it to be tested.
const PREG_QUOTE_LOW_LEN: u32 = 31;

/// Bitmap of the metacharacters in the high ASCII window, indexed by `byte - 91`.
///
/// Bit `n` is set when the character `91 + n` must be prefixed with a backslash, covering
/// `[`(91) `\`(92) `]`(93) `^`(94) `{`(123) `|`(124) `}`(125). The window is 35 characters
/// wide, so it fits one 64-bit register.
const PREG_QUOTE_HIGH_MASK: i64 = 0x7_0000_000F;

/// First byte covered by `PREG_QUOTE_HIGH_MASK`.
const PREG_QUOTE_HIGH_START: u32 = 91;

/// Width of the high window in characters; `byte - 91` must stay below it to be tested.
const PREG_QUOTE_HIGH_LEN: u32 = 35;

/// Emits the `__rt_preg_quote` runtime helper for PHP's `preg_quote()`.
///
/// ABI (AArch64):
///   Input:  `x1` = source pointer, `x2` = source length,
///           `x3` = delimiter pointer, `x4` = delimiter length (zero = no delimiter).
///   Output: `x1` = result pointer, `x2` = result length.
///
/// ABI (x86_64 System V):
///   Input:  `rdi` = source pointer, `rsi` = source length,
///           `rdx` = delimiter pointer, `rcx` = delimiter length (zero = no delimiter).
///   Output: `rax` = result pointer, `rdx` = result length.
///
/// Only the first delimiter byte is read, matching php-src's `ZSTR_VAL(delim)[0]`. An empty
/// input reserves and publishes zero bytes, which matches PHP's empty-string result. The
/// result is published through `__rt_concat_publish`, so it lives in the shared concat
/// scratch while it fits and in an owned heap block otherwise.
pub fn emit_preg_quote(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_quote_linux_x86_64(emitter);
        return;
    }
    emit_preg_quote_aarch64(emitter);
}

/// Emits the AArch64 variant of `__rt_preg_quote`.
fn emit_preg_quote_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_quote ---");
    emitter.label_global("__rt_preg_quote");

    // -- reserve the worst-case four-bytes-per-input-byte result before writing anything --
    emitter.instruction("sub sp, sp, #48");                                     // allocate spill space for the borrowed argument pairs
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save the frame pointer and return address across the reservation call
    emitter.instruction("add x29, sp, #32");                                    // establish the preg_quote helper frame pointer
    emitter.instruction("stp x1, x2, [sp]");                                    // save the source pointer and length across the reservation call
    emitter.instruction("stp x3, x4, [sp, #16]");                               // save the delimiter pointer and length across the reservation call
    emitter.instruction("adds x0, x2, x2");                                     // compute twice the source length
    emitter.instruction("b.cs __rt_preg_quote_size_overflow");                  // reject a wrapped size instead of reserving a too-small destination
    emitter.instruction("adds x0, x0, x0");                                     // compute the worst-case result size as 4 * source length
    emitter.instruction("b.cs __rt_preg_quote_size_overflow");                  // reject a wrapped size instead of reserving a too-small destination
    emitter.instruction("bl __rt_concat_reserve");                              // reserve scratch or heap storage for the escaped result
    emitter.instruction("mov x9, x0");                                          // destination cursor
    emitter.instruction("mov x10, x0");                                         // save the result start for the published pointer
    emitter.instruction("ldp x1, x2, [sp]");                                    // reload the borrowed source pointer and length
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // reload the borrowed delimiter pointer and length
    emitter.instruction("mov x11, x2");                                         // remaining source byte count
    emitter.instruction("mov w17, #0");                                         // default: no delimiter byte is escaped
    emitter.instruction("cbz x4, __rt_preg_quote_have_delim");                  // a zero delimiter length means no delimiter
    emitter.instruction("ldrb w17, [x3]");                                      // php-src reads only the first delimiter byte
    emitter.label("__rt_preg_quote_have_delim");
    abi::emit_load_int_immediate(emitter, "x15", PREG_QUOTE_LOW_MASK);
    abi::emit_load_int_immediate(emitter, "x16", PREG_QUOTE_HIGH_MASK);

    emitter.label("__rt_preg_quote_loop");
    emitter.instruction("cbz x11, __rt_preg_quote_done");                       // finish once every source byte has been consumed
    emitter.instruction("ldrb w12, [x1], #1");                                  // load the next source byte and advance the source cursor
    emitter.instruction("sub x11, x11, #1");                                    // record that one source byte has been consumed
    emitter.instruction(&format!("sub w13, w12, #{PREG_QUOTE_LOW_START}"));     // index the low bitmap by shifting the byte into window space
    emitter.instruction(&format!("cmp w13, #{PREG_QUOTE_LOW_LEN}"));            // is the byte outside the low window (unsigned, so low bytes wrap high)?
    emitter.instruction("b.hs __rt_preg_quote_high_window");                    // bytes outside the low window try the high window
    emitter.instruction("lsr x14, x15, x13");                                   // move this character's low escape bit into position 0
    emitter.instruction("tbz x14, #0, __rt_preg_quote_high_window");            // characters without a low escape bit try the high window
    emitter.instruction("b __rt_preg_quote_escape");                            // metacharacters take the backslash prefix

    emitter.label("__rt_preg_quote_high_window");
    emitter.instruction(&format!("sub w13, w12, #{PREG_QUOTE_HIGH_START}"));    // index the high bitmap by shifting the byte into window space
    emitter.instruction(&format!("cmp w13, #{PREG_QUOTE_HIGH_LEN}"));           // is the byte outside the high window (unsigned, so low bytes wrap high)?
    emitter.instruction("b.hs __rt_preg_quote_nul_check");                      // bytes outside both windows are not metacharacters
    emitter.instruction("lsr x14, x16, x13");                                   // move this character's high escape bit into position 0
    emitter.instruction("tbz x14, #0, __rt_preg_quote_nul_check");              // characters without a high escape bit are not metacharacters
    emitter.instruction("b __rt_preg_quote_escape");                            // metacharacters take the backslash prefix

    emitter.label("__rt_preg_quote_nul_check");
    emitter.instruction("cbnz w12, __rt_preg_quote_delim_check");               // non-NUL bytes try the delimiter comparison
    emitter.instruction("mov w13, #92");                                        // ASCII backslash begins the NUL escape
    emitter.instruction("strb w13, [x9], #1");                                  // write the backslash of the `\000` escape
    emitter.instruction("mov w13, #48");                                        // ASCII zero fills the three octal digits
    emitter.instruction("strb w13, [x9], #1");                                  // write the first octal digit
    emitter.instruction("strb w13, [x9], #1");                                  // write the second octal digit
    emitter.instruction("strb w13, [x9], #1");                                  // write the third octal digit
    emitter.instruction("b __rt_preg_quote_loop");                              // continue with the next source byte

    emitter.label("__rt_preg_quote_delim_check");
    emitter.instruction("cmp w12, w17");                                        // does the byte equal the delimiter byte?
    emitter.instruction("b.ne __rt_preg_quote_store");                          // other bytes are copied through untouched

    emitter.label("__rt_preg_quote_escape");
    emitter.instruction("mov w13, #92");                                        // ASCII backslash is the escape prefix
    emitter.instruction("strb w13, [x9], #1");                                  // write the escape prefix ahead of the byte

    emitter.label("__rt_preg_quote_store");
    emitter.instruction("strb w12, [x9], #1");                                  // copy the source byte itself into the result
    emitter.instruction("b __rt_preg_quote_loop");                              // continue with the next source byte

    emitter.label("__rt_preg_quote_done");
    emitter.instruction("mov x1, x10");                                         // return the escaped string start pointer
    emitter.instruction("sub x2, x9, x10");                                     // the written byte count is the result length
    emitter.instruction("bl __rt_concat_publish");                              // advance the concat scratch offset only for scratch-backed results
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore the frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the preg_quote helper frame
    emitter.instruction("ret");                                                 // return the escaped string as a PHP string pair

    // -- impossible result size: report the shared allocation-overflow fatal error --
    emitter.label("__rt_preg_quote_size_overflow");
    emitter.instruction("b __rt_alloc_overflow");                               // unconditional branch keeps the fatal trampoline cross-atom safe
}

/// Emits `__rt_preg_quote` for x86_64 Linux using the System V ABI.
///
/// Uses `bt` against the escape bitmaps so the membership tests need no `cl` shift count,
/// which keeps the source countdown in `rcx` and the byte scratch in `rax`.
fn emit_preg_quote_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_quote ---");
    emitter.label_global("__rt_preg_quote");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer across the reservation and publish calls
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the borrowed argument pairs
    emitter.instruction("sub rsp, 48");                                         // reserve aligned spill slots for the source and delimiter pairs
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the source pointer across the reservation call
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the source byte count across the reservation call
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the delimiter pointer across the reservation call
    emitter.instruction("mov QWORD PTR [rbp - 32], rcx");                       // save the delimiter byte count across the reservation call
    emitter.instruction("mov rax, rsi");                                        // seed the result size from the source byte count
    emitter.instruction("add rax, rax");                                        // compute twice the source length
    emitter.instruction("jc __rt_preg_quote_size_overflow");                    // reject a wrapped size instead of reserving a too-small destination
    emitter.instruction("add rax, rax");                                        // compute the worst-case result size as 4 * source length
    emitter.instruction("jc __rt_preg_quote_size_overflow");                    // reject a wrapped size instead of reserving a too-small destination
    emitter.instruction("call __rt_concat_reserve");                            // reserve scratch or heap storage for the escaped result
    emitter.instruction("mov r9, rax");                                         // destination cursor
    emitter.instruction("mov r10, rax");                                        // save the result start for the published pointer
    emitter.instruction("mov r8, QWORD PTR [rbp - 8]");                         // reload the borrowed source pointer as a read cursor
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // reload the source byte count as a decrementing counter
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the delimiter byte count
    emitter.instruction("xor edi, edi");                                        // default: no delimiter byte is escaped
    emitter.instruction("test rax, rax");                                       // is the delimiter length zero?
    emitter.instruction("je __rt_preg_quote_have_delim");                       // a zero delimiter length means no delimiter
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload the delimiter pointer
    emitter.instruction("movzx edi, BYTE PTR [rdi]");                           // php-src reads only the first delimiter byte
    emitter.label("__rt_preg_quote_have_delim");
    emitter.instruction(&format!("mov r11, 0x{PREG_QUOTE_LOW_MASK:x}"));        // materialize the low escape bitmap for the membership test
    emitter.instruction(&format!("mov rsi, 0x{PREG_QUOTE_HIGH_MASK:x}"));       // materialize the high escape bitmap for the membership test

    emitter.label("__rt_preg_quote_loop");
    emitter.instruction("test rcx, rcx");                                       // stop once every source byte has been consumed
    emitter.instruction("je __rt_preg_quote_done");                             // finish when the source string has been fully escaped
    emitter.instruction("movzx eax, BYTE PTR [r8]");                            // load the next source byte and widen it for the window tests
    emitter.instruction("add r8, 1");                                           // advance the source cursor after consuming one byte
    emitter.instruction("sub rcx, 1");                                          // record that one source byte has been consumed
    emitter.instruction("mov edx, eax");                                        // copy the source byte before shifting it into window space
    emitter.instruction(&format!("sub edx, {PREG_QUOTE_LOW_START}"));           // index the low bitmap by shifting the byte into window space
    emitter.instruction(&format!("cmp edx, {PREG_QUOTE_LOW_LEN}"));             // is the byte outside the low window (unsigned, so low bytes wrap high)?
    emitter.instruction("jae __rt_preg_quote_high_window");                     // bytes outside the low window try the high window
    emitter.instruction("bt r11, rdx");                                         // test this character's low escape bit inside the bitmap
    emitter.instruction("jnc __rt_preg_quote_high_window");                     // characters without a low escape bit try the high window
    emitter.instruction("jmp __rt_preg_quote_escape");                          // metacharacters take the backslash prefix

    emitter.label("__rt_preg_quote_high_window");
    emitter.instruction("mov edx, eax");                                        // copy the source byte before shifting it into window space
    emitter.instruction(&format!("sub edx, {PREG_QUOTE_HIGH_START}"));          // index the high bitmap by shifting the byte into window space
    emitter.instruction(&format!("cmp edx, {PREG_QUOTE_HIGH_LEN}"));            // is the byte outside the high window (unsigned, so low bytes wrap high)?
    emitter.instruction("jae __rt_preg_quote_nul_check");                       // bytes outside both windows are not metacharacters
    emitter.instruction("bt rsi, rdx");                                         // test this character's high escape bit inside the bitmap
    emitter.instruction("jnc __rt_preg_quote_nul_check");                       // characters without a high escape bit are not metacharacters
    emitter.instruction("jmp __rt_preg_quote_escape");                          // metacharacters take the backslash prefix

    emitter.label("__rt_preg_quote_nul_check");
    emitter.instruction("test al, al");                                         // is the source byte NUL?
    emitter.instruction("jnz __rt_preg_quote_delim_check");                     // non-NUL bytes try the delimiter comparison
    emitter.instruction("mov BYTE PTR [r9], 92");                               // write the backslash of the `\000` escape
    emitter.instruction("add r9, 1");                                           // advance the destination cursor past the backslash
    emitter.instruction("mov BYTE PTR [r9], 48");                               // write the first octal digit of the NUL escape
    emitter.instruction("add r9, 1");                                           // advance the destination cursor past the first digit
    emitter.instruction("mov BYTE PTR [r9], 48");                               // write the second octal digit of the NUL escape
    emitter.instruction("add r9, 1");                                           // advance the destination cursor past the second digit
    emitter.instruction("mov BYTE PTR [r9], 48");                               // write the third octal digit of the NUL escape
    emitter.instruction("add r9, 1");                                           // advance the destination cursor past the third digit
    emitter.instruction("jmp __rt_preg_quote_loop");                            // continue with the next source byte

    emitter.label("__rt_preg_quote_delim_check");
    emitter.instruction("cmp al, dil");                                         // does the byte equal the delimiter byte?
    emitter.instruction("jne __rt_preg_quote_store");                           // other bytes are copied through untouched

    emitter.label("__rt_preg_quote_escape");
    emitter.instruction("mov BYTE PTR [r9], 92");                               // write the ASCII backslash escape prefix
    emitter.instruction("add r9, 1");                                           // advance the destination cursor past the escape prefix

    emitter.label("__rt_preg_quote_store");
    emitter.instruction("mov BYTE PTR [r9], al");                               // copy the source byte itself into the result
    emitter.instruction("add r9, 1");                                           // advance the destination cursor past the copied byte
    emitter.instruction("jmp __rt_preg_quote_loop");                            // continue with the next source byte

    emitter.label("__rt_preg_quote_done");
    emitter.instruction("mov rax, r10");                                        // return the escaped string start pointer
    emitter.instruction("mov rdx, r9");                                         // copy the destination cursor into the length scratch register
    emitter.instruction("sub rdx, r10");                                        // the written byte count is the result length
    emitter.instruction("call __rt_concat_publish");                            // advance the concat scratch offset only for scratch-backed results
    emitter.instruction("add rsp, 48");                                         // release the preg_quote spill slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the escaped string as a PHP string pair

    // -- impossible result size: report the shared allocation-overflow fatal error --
    emitter.label("__rt_preg_quote_size_overflow");
    emitter.instruction("jmp __rt_alloc_overflow");                             // unconditional branch keeps the fatal trampoline reachable from every caller
}
