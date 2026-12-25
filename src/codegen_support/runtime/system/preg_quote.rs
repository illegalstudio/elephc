//! Purpose:
//! Emits the `__rt_preg_quote` runtime helper for PHP's `preg_quote()`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::system`.
//!
//! Key details:
//! - Mirrors php-src's `PHP_FUNCTION(preg_quote)` exactly: the 21 metacharacters
//!   `. \ + * ? [ ^ ] $ ( ) { } = ! > < | : - #` are backslash-escaped, NUL becomes
//!   the four bytes `\000`, and the first byte of the optional delimiter string is
//!   escaped as well. An empty input returns an empty string.
//! - The escaped bytes are written into the shared `_concat_buf` scratch buffer and
//!   `_concat_off` is advanced, like the other string-transform helpers.
//! - Pure byte work: no PCRE2 shim dependency, so this helper is emitted unconditionally.
//! - AArch64 input: x1=str ptr, x2=str len, x3=delim ptr, x4=delim len; output x1=ptr, x2=len.
//! - x86_64 input: rdi=str ptr, rsi=str len, rdx=delim ptr, rcx=delim len; output rax=ptr, rdx=len.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

// Bitmask of the 21 escaped metacharacters below code point 64 (bit = code point).
const MASK_LO: u64 = 0xF400_6F1A_0000_0000;
// Bitmask of the escaped metacharacters in [64, 128) (bit = code point - 64).
const MASK_HI: u64 = 0x3800_0000_7800_0000;

/// Emits `__rt_preg_quote` for the active supported target.
pub(crate) fn emit_preg_quote(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_preg_quote_linux_x86_64(emitter);
        return;
    }
    emit_preg_quote_arm64(emitter);
}

/// Emits the AArch64 variant of `__rt_preg_quote`.
fn emit_preg_quote_arm64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_quote ---");
    emitter.label_global("__rt_preg_quote");

    // Stack layout: [sp,#0]=str ptr, [sp,#8]=len, [sp,#16]=delim char,
    // [sp,#24]=out base, [sp,#32]=write cursor, [sp,#40]=index, [sp,#48]=fp/lr.
    emitter.instruction("sub sp, sp, #64");
    emitter.instruction("stp x29, x30, [sp, #48]");
    emitter.instruction("add x29, sp, #48");
    emitter.instruction("str x1, [sp, #0]");                                    // save str ptr
    emitter.instruction("str x2, [sp, #8]");                                    // save str len

    // -- resolve the delimiter char: first byte of the delimiter string, or 0 --
    emitter.instruction("mov x9, #0");                                          // default delimiter char is NUL
    emitter.instruction("cbz x4, __rt_preg_quote_delim_done");                  // null/empty delimiter → NUL
    emitter.instruction("cbz x3, __rt_preg_quote_delim_done");                  // null delimiter pointer → NUL
    emitter.instruction("ldrb w9, [x3]");                                       // load the delimiter's first byte
    emitter.label("__rt_preg_quote_delim_done");
    emitter.instruction("str x9, [sp, #16]");                                   // save delimiter char

    // -- load the metacharacter bitmasks --
    emitter.instruction("movz x13, #0x6f1a, lsl #32");                          // MASK_LO low half
    emitter.instruction("movk x13, #0xf400, lsl #48");                          // MASK_LO = 0xf4006f1a00000000
    emitter.instruction("movz x14, #0x7800, lsl #16");                          // MASK_HI low half
    emitter.instruction("movk x14, #0x3800, lsl #48");                          // MASK_HI = 0x3800000078000000

    // -- out = _concat_buf + _concat_off --
    abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // load current concat offset
    abi::emit_symbol_address(emitter, "x11", "_concat_buf");
    emitter.instruction("add x11, x11, x10");                                   // out = concat_buf + concat_off
    emitter.instruction("str x11, [sp, #24]");                                  // save out base
    emitter.instruction("str x11, [sp, #32]");                                  // save write cursor
    emitter.instruction("str xzr, [sp, #40]");                                  // index = 0
    emitter.instruction("ldr x2, [sp, #8]");
    emitter.instruction("cbz x2, __rt_preg_quote_ret_empty");                   // empty input → empty output

    emitter.label("__rt_preg_quote_loop");
    emitter.instruction("ldr x5, [sp, #40]");                                   // reload index
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload len
    emitter.instruction("cmp x5, x2");
    emitter.instruction("b.hs __rt_preg_quote_done");                          // index >= len → finished
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload str ptr
    emitter.instruction("add x6, x1, x5");
    emitter.instruction("ldrb w6, [x6]");                                       // c = str[i]
    emitter.instruction("cbz w6, __rt_preg_quote_nul");                         // NUL → \000
    emitter.instruction("cmp x6, #64");
    emitter.instruction("b.hs __rt_preg_quote_hi");                             // c >= 64 → high mask
    emitter.instruction("lsr x7, x13, x6");                                     // MASK_LO >> c
    emitter.instruction("tst x7, #1");
    emitter.instruction("b.ne __rt_preg_quote_esc");                            // metacharacter → escape
    emitter.instruction("b __rt_preg_quote_delim_check");
    emitter.label("__rt_preg_quote_hi");
    emitter.instruction("cmp x6, #128");
    emitter.instruction("b.hs __rt_preg_quote_plain");                          // c >= 128 → never escaped
    emitter.instruction("sub x7, x6, #64");
    emitter.instruction("lsr x7, x14, x7");                                     // MASK_HI >> (c - 64)
    emitter.instruction("tst x7, #1");
    emitter.instruction("b.ne __rt_preg_quote_esc");                            // metacharacter → escape
    emitter.label("__rt_preg_quote_delim_check");
    emitter.instruction("ldr x9, [sp, #16]");                                   // reload delimiter char
    emitter.instruction("cmp x6, x9");
    emitter.instruction("b.eq __rt_preg_quote_esc");                            // delimiter char → escape
    emitter.instruction("b __rt_preg_quote_plain");

    emitter.label("__rt_preg_quote_esc");
    emitter.instruction("ldr x11, [sp, #32]");                                  // reload write cursor
    emitter.instruction("mov x12, #92");                                        // '\\'
    emitter.instruction("strb w12, [x11], #1");                                 // write backslash
    emitter.instruction("strb w6, [x11], #1");                                  // write the char itself
    emitter.instruction("str x11, [sp, #32]");                                  // save write cursor
    emitter.instruction("b __rt_preg_quote_next");

    emitter.label("__rt_preg_quote_nul");
    emitter.instruction("ldr x11, [sp, #32]");                                  // reload write cursor
    emitter.instruction("mov x12, #92");                                        // '\\'
    emitter.instruction("strb w12, [x11], #1");                                 // write backslash
    emitter.instruction("mov x12, #48");                                        // '0'
    emitter.instruction("strb w12, [x11], #1");                                 // write '0'
    emitter.instruction("strb w12, [x11], #1");                                 // write '0'
    emitter.instruction("strb w12, [x11], #1");                                 // write '0'
    emitter.instruction("str x11, [sp, #32]");                                  // save write cursor
    emitter.instruction("b __rt_preg_quote_next");

    emitter.label("__rt_preg_quote_plain");
    emitter.instruction("ldr x11, [sp, #32]");                                  // reload write cursor
    emitter.instruction("strb w6, [x11], #1");                                  // write the char
    emitter.instruction("str x11, [sp, #32]");                                  // save write cursor

    emitter.label("__rt_preg_quote_next");
    emitter.instruction("ldr x5, [sp, #40]");
    emitter.instruction("add x5, x5, #1");                                      // index++
    emitter.instruction("str x5, [sp, #40]");
    emitter.instruction("b __rt_preg_quote_loop");

    emitter.label("__rt_preg_quote_done");
    emitter.instruction("ldr x11, [sp, #32]");                                  // write cursor
    emitter.instruction("ldr x10, [sp, #24]");                                  // out base
    emitter.instruction("sub x2, x11, x10");                                    // result length
    abi::emit_symbol_address(emitter, "x9", "_concat_off");
    emitter.instruction("ldr x10, [x9]");                                       // reload concat offset
    emitter.instruction("add x10, x10, x2");                                   // advance by the written bytes
    emitter.instruction("str x10, [x9]");                                       // store updated concat offset
    emitter.instruction("ldr x1, [sp, #24]");                                  // result ptr = out base
    emitter.instruction("b __rt_preg_quote_ret");

    emitter.label("__rt_preg_quote_ret_empty");
    emitter.instruction("ldr x1, [sp, #0]");                                   // empty result keeps the input pointer
    emitter.instruction("mov x2, #0");                                          // length 0

    emitter.label("__rt_preg_quote_ret");
    emitter.instruction("ldp x29, x30, [sp, #48]");
    emitter.instruction("add sp, sp, #64");
    emitter.instruction("ret");                                                 // return ptr in x1, len in x2
}

/// Emits the x86_64 Linux variant of `__rt_preg_quote`.
fn emit_preg_quote_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: preg_quote ---");
    emitter.label_global("__rt_preg_quote");

    // Stack layout: [rsp+0]=str ptr, [rsp+8]=len, [rsp+16]=delim char,
    // [rsp+24]=out base, [rsp+32]=write cursor, [rsp+40]=index.
    // (r5/r6/r7 are avoided: this assembler rejects them in Intel syntax.)
    emitter.instruction("push rbp");
    emitter.instruction("mov rbp, rsp");
    emitter.instruction("sub rsp, 64");
    emitter.instruction("mov QWORD PTR [rsp + 0], rdi");                       // save str ptr
    emitter.instruction("mov QWORD PTR [rsp + 8], rsi");                       // save str len

    // -- resolve the delimiter char: first byte of the delimiter string, or 0 --
    emitter.instruction("xor r8d, r8d");                                        // default delimiter char is NUL
    emitter.instruction("test rcx, rcx");                                       // null/empty delimiter length → NUL
    emitter.instruction("jz __rt_preg_quote_delim_done_x");
    emitter.instruction("test rdx, rdx");                                       // null delimiter pointer → NUL
    emitter.instruction("jz __rt_preg_quote_delim_done_x");
    emitter.instruction("movzx r9d, BYTE PTR [rdx]");                           // load the delimiter's first byte
    emitter.label("__rt_preg_quote_delim_done_x");
    emitter.instruction("mov QWORD PTR [rsp + 16], r9");                        // save delimiter char

    // -- load the metacharacter bitmasks --
    emitter.instruction(&format!("movabs r13, 0x{:x}", MASK_LO));               // low-half metacharacter mask
    emitter.instruction(&format!("movabs r14, 0x{:x}", MASK_HI));               // high-half metacharacter mask

    // -- out = _concat_buf + _concat_off --
    abi::emit_symbol_address(emitter, "r9", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // load current concat offset
    abi::emit_symbol_address(emitter, "r11", "_concat_buf");
    emitter.instruction("add r11, r10");                                        // out = concat_buf + concat_off
    emitter.instruction("mov QWORD PTR [rsp + 24], r11");                       // save out base
    emitter.instruction("mov QWORD PTR [rsp + 32], r11");                       // save write cursor
    emitter.instruction("mov QWORD PTR [rsp + 40], 0");                         // index = 0
    emitter.instruction("cmp QWORD PTR [rsp + 8], 0");
    emitter.instruction("je __rt_preg_quote_ret_empty_x");                      // empty input → empty output

    emitter.label("__rt_preg_quote_loop_x");
    emitter.instruction("mov r15, QWORD PTR [rsp + 40]");                       // reload index
    emitter.instruction("cmp r15, QWORD PTR [rsp + 8]");
    emitter.instruction("jae __rt_preg_quote_done_x");                          // index >= len → finished
    emitter.instruction("mov rdi, QWORD PTR [rsp + 0]");                       // reload str ptr
    emitter.instruction("movzx ebx, BYTE PTR [rdi + r15]");                     // c = str[i]
    emitter.instruction("test ebx, ebx");
    emitter.instruction("jz __rt_preg_quote_nul_x");                            // NUL → \\000
    emitter.instruction("cmp rbx, 64");
    emitter.instruction("jae __rt_preg_quote_hi_x");                            // c >= 64 → high mask
    emitter.instruction("mov r10, r13");                                        // copy low mask
    emitter.instruction("mov rcx, rbx");                                        // shift count = c
    emitter.instruction("shr r10, cl");                                         // MASK_LO >> c
    emitter.instruction("test r10, 1");
    emitter.instruction("jnz __rt_preg_quote_esc_x");                           // metacharacter → escape
    emitter.instruction("jmp __rt_preg_quote_delim_check_x");
    emitter.label("__rt_preg_quote_hi_x");
    emitter.instruction("cmp rbx, 128");
    emitter.instruction("jae __rt_preg_quote_plain_x");                         // c >= 128 → never escaped
    emitter.instruction("mov r10, rbx");
    emitter.instruction("sub r10, 64");                                         // c - 64 (two-operand form: GAS parses 3-operand sub as EVEX)
    emitter.instruction("mov rcx, r10");
    emitter.instruction("mov r10, r14");
    emitter.instruction("shr r10, cl");                                         // MASK_HI >> (c - 64)
    emitter.instruction("test r10, 1");
    emitter.instruction("jnz __rt_preg_quote_esc_x");                           // metacharacter → escape
    emitter.label("__rt_preg_quote_delim_check_x");
    emitter.instruction("mov r9, QWORD PTR [rsp + 16]");                        // reload delimiter char
    emitter.instruction("cmp rbx, r9");
    emitter.instruction("je __rt_preg_quote_esc_x");                            // delimiter char → escape
    emitter.instruction("jmp __rt_preg_quote_plain_x");

    emitter.label("__rt_preg_quote_esc_x");
    emitter.instruction("mov r11, QWORD PTR [rsp + 32]");                       // reload write cursor
    emitter.instruction("mov r10b, 92");                                        // '\\'
    emitter.instruction("mov BYTE PTR [r11], r10b");                            // write backslash
    emitter.instruction("add r11, 1");
    emitter.instruction("mov BYTE PTR [r11], bl");                              // write the char itself
    emitter.instruction("add r11, 1");
    emitter.instruction("mov QWORD PTR [rsp + 32], r11");                       // save write cursor
    emitter.instruction("jmp __rt_preg_quote_next_x");

    emitter.label("__rt_preg_quote_nul_x");
    emitter.instruction("mov r11, QWORD PTR [rsp + 32]");                       // reload write cursor
    emitter.instruction("mov r10b, 92");                                        // '\\'
    emitter.instruction("mov BYTE PTR [r11], r10b");                            // write backslash
    emitter.instruction("add r11, 1");
    emitter.instruction("mov r10b, 48");                                        // '0'
    emitter.instruction("mov BYTE PTR [r11], r10b");                            // write '0'
    emitter.instruction("add r11, 1");
    emitter.instruction("mov BYTE PTR [r11], r10b");                            // write '0'
    emitter.instruction("add r11, 1");
    emitter.instruction("mov BYTE PTR [r11], r10b");                            // write '0'
    emitter.instruction("add r11, 1");
    emitter.instruction("mov QWORD PTR [rsp + 32], r11");                       // save write cursor
    emitter.instruction("jmp __rt_preg_quote_next_x");

    emitter.label("__rt_preg_quote_plain_x");
    emitter.instruction("mov r11, QWORD PTR [rsp + 32]");                       // reload write cursor
    emitter.instruction("mov BYTE PTR [r11], bl");                              // write the char
    emitter.instruction("add r11, 1");
    emitter.instruction("mov QWORD PTR [rsp + 32], r11");                       // save write cursor

    emitter.label("__rt_preg_quote_next_x");
    emitter.instruction("add QWORD PTR [rsp + 40], 1");                         // index++
    emitter.instruction("jmp __rt_preg_quote_loop_x");

    emitter.label("__rt_preg_quote_done_x");
    emitter.instruction("mov r11, QWORD PTR [rsp + 32]");                       // write cursor
    emitter.instruction("mov r10, QWORD PTR [rsp + 24]");                       // out base
    emitter.instruction("mov rdx, r11");
    emitter.instruction("sub rdx, r10");                                        // result length
    abi::emit_symbol_address(emitter, "r9", "_concat_off");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // reload concat offset
    emitter.instruction("add r10, rdx");                                        // advance by the written bytes
    emitter.instruction("mov QWORD PTR [r9], r10");                             // store updated concat offset
    emitter.instruction("mov rax, QWORD PTR [rsp + 24]");                       // result ptr = out base
    emitter.instruction("jmp __rt_preg_quote_ret_x");

    emitter.label("__rt_preg_quote_ret_empty_x");
    emitter.instruction("mov rax, QWORD PTR [rsp + 0]");                        // empty result keeps the input pointer
    emitter.instruction("xor edx, edx");                                        // length 0

    emitter.label("__rt_preg_quote_ret_x");
    emitter.instruction("add rsp, 64");
    emitter.instruction("pop rbp");
    emitter.instruction("ret");                                                 // return ptr in rax, len in rdx
}
