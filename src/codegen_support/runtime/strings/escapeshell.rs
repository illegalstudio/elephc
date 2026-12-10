//! Purpose:
//! Emits the `__rt_escapeshellarg` and `__rt_escapeshellcmd` runtime helpers for the PHP
//! builtins of the same name, and `__rt_cmd_max_len`, the `sysconf(_SC_ARG_MAX)` cache they
//! share.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::strings`.
//!
//! Key details:
//! - Ports php-src's POSIX `php_escape_shell_arg()` and `php_escape_shell_cmd()`
//!   (`ext/standard/exec.c`). The source arrives in `x1`/`x2` (AArch64) or `rax`/`rdx`
//!   (x86_64) and the result leaves in the same pair. A status leaves in `x0` / `rcx`, see
//!   [`EscapeStatus`]; the backend lowering turns every failure into PHP's `ValueError`.
//! - Like `php_mblen()`, bytes are classified with libc `mblen()` under the active
//!   `LC_CTYPE`: a sequence of two or more bytes is copied unchanged, an invalid byte is
//!   dropped, and a one-byte character goes through the escaping rules. A compiled program
//!   starts in PHP's `C.UTF-8` (`__rt_startup_locale`), so valid UTF-8 survives and a lone
//!   `0xFF` disappears, as in PHP. ASCII bytes skip the libc call: every locale charset a
//!   libc accepts encodes them as one-byte characters.
//! - Like php-src, the helpers never reset `mblen()`'s hidden state. glibc starts every call
//!   afresh; Darwin keeps a sequence a source ends in the middle of and joins it with the next
//!   non-ASCII byte it classifies, in this call or a later one, as PHP does there.
//! - The limit is PHP's `cmd_max_len`, `sysconf(_SC_ARG_MAX)` or `_POSIX_ARG_MAX` (4096) when
//!   that fails. php-src reads it at module startup; the helpers read it on first use and
//!   keep it in `_rt_cmd_max_len`, which differs only if the program changed its stack
//!   limit before its first escape call.
//! - The result is reserved at its worst case (`4 * len + 2` for an argument, `2 * len` for
//!   a command) and published at its written length. A result past the limit releases a
//!   heap-backed reservation before reporting it.

use crate::codegen_support::abi;
use crate::codegen_support::emit::Emitter;
use crate::codegen_support::platform::Arch;

/// Data symbol caching `sysconf(_SC_ARG_MAX)`; zero until the first escape call.
pub const CMD_MAX_LEN_SYMBOL: &str = "_rt_cmd_max_len";

/// Runtime label of the `cmd_max_len` reader.
const CMD_MAX_LEN: &str = "__rt_cmd_max_len";

/// php-src's fallback when `sysconf(_SC_ARG_MAX)` fails.
const POSIX_ARG_MAX: i64 = 4096;

/// Status a helper reports in `x0` (AArch64) or `rcx` (x86_64).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EscapeStatus {
    /// The escaped string is in the result registers.
    Ok = 0,
    /// The input contains a NUL byte (`Z_PARAM_PATH_STR`).
    NulByte = 1,
    /// The input is longer than `cmd_max_len - 3`.
    InputTooLong = 2,
    /// The escaped result is longer than `cmd_max_len + 1`.
    ResultTooLong = 3,
}

/// Which of the two php-src escapers a helper implements.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    /// `escapeshellarg()`: wrap in single quotes, turn each `'` into `'\''`.
    Arg,
    /// `escapeshellcmd()`: backslash shell metacharacters and unpaired quotes.
    Cmd,
}

impl Mode {
    /// Runtime label of the helper, also the prefix of its local labels.
    fn symbol(self) -> &'static str {
        match self {
            Mode::Arg => "__rt_escapeshellarg",
            Mode::Cmd => "__rt_escapeshellcmd",
        }
    }
}

/// The one-byte characters `escapeshellcmd()` always backslashes, besides `0xFF`.
const CMD_METACHARACTERS: &[u8] = b"#&;`|*?~<>^()[]{}$\\\n";

/// Bit `b` is set for each metacharacter `b` below 64.
const CMD_MASK_LOW: u64 = metacharacter_mask(0);

/// Bit `b - 64` is set for each metacharacter `b` from 64 to 127.
const CMD_MASK_HIGH: u64 = metacharacter_mask(64);

/// Builds the bitmap of the metacharacters in `[base, base + 64)`.
const fn metacharacter_mask(base: u8) -> u64 {
    let mut mask = 0u64;
    let mut index = 0;
    while index < CMD_METACHARACTERS.len() {
        let byte = CMD_METACHARACTERS[index];
        if byte >= base && byte - base < 64 {
            mask |= 1 << (byte - base);
        }
        index += 1;
    }
    mask
}

/// Emits `__rt_cmd_max_len`, `__rt_escapeshellarg` and `__rt_escapeshellcmd`.
pub fn emit_escapeshell(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_cmd_max_len_aarch64(emitter);
            emit_aarch64(emitter, Mode::Arg);
            emit_aarch64(emitter, Mode::Cmd);
        }
        Arch::X86_64 => {
            emit_cmd_max_len_x86_64(emitter);
            emit_x86_64(emitter, Mode::Arg);
            emit_x86_64(emitter, Mode::Cmd);
        }
    }
}

/// Emits the AArch64 `__rt_cmd_max_len`: returns the cached limit in `x0`, reading
/// `sysconf(_SC_ARG_MAX)` on the first call.
fn emit_cmd_max_len_aarch64(e: &mut Emitter) {
    let name = e.platform.sc_arg_max();
    e.blank();
    e.comment("--- runtime: cmd_max_len ---");
    e.label_global(CMD_MAX_LEN);
    abi::emit_load_symbol_to_reg(e, "x0", CMD_MAX_LEN_SYMBOL, 0);
    e.instruction("cbnz x0, __rt_cmd_max_len_done");                            // already read
    e.instruction("stp x29, x30, [sp, #-16]!");                                 // save the frame pointer and return address
    e.instruction("mov x29, sp");                                               // establish the helper frame
    e.instruction(&format!("mov x0, #{name}"));                                 // _SC_ARG_MAX of the target libc
    e.bl_c("sysconf");                                                          // the argument and environment size limit
    e.instruction("cmn x0, #1");                                                // did sysconf fail?
    e.instruction("b.ne __rt_cmd_max_len_store");                               // no: keep its answer
    e.instruction(&format!("mov x0, #{POSIX_ARG_MAX}"));                        // php-src falls back to _POSIX_ARG_MAX
    e.label("__rt_cmd_max_len_store");
    abi::emit_store_reg_to_symbol(e, "x0", CMD_MAX_LEN_SYMBOL, 0);
    e.instruction("ldp x29, x30, [sp], #16");                                   // restore the frame pointer and return address
    e.label("__rt_cmd_max_len_done");
    e.instruction("ret");                                                       // return the limit
}

/// Emits the x86_64 SysV `__rt_cmd_max_len`: returns the cached limit in `rax`.
fn emit_cmd_max_len_x86_64(e: &mut Emitter) {
    let name = e.platform.sc_arg_max();
    e.blank();
    e.comment("--- runtime: cmd_max_len ---");
    e.label_global(CMD_MAX_LEN);
    abi::emit_load_symbol_to_reg(e, "rax", CMD_MAX_LEN_SYMBOL, 0);
    e.instruction("test rax, rax");                                             // was the limit read already?
    e.instruction("jnz __rt_cmd_max_len_done_linux_x86_64");                    // yes
    e.instruction("push rbp");                                                  // save the caller frame pointer and align the stack
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction(&format!("mov edi, {name}"));                                 // _SC_ARG_MAX of the target libc
    e.bl_c("sysconf");                                                          // the argument and environment size limit
    e.instruction("cmp rax, -1");                                               // did sysconf fail?
    e.instruction("jne __rt_cmd_max_len_store_linux_x86_64");                   // no: keep its answer
    e.instruction(&format!("mov eax, {POSIX_ARG_MAX}"));                        // php-src falls back to _POSIX_ARG_MAX
    e.label("__rt_cmd_max_len_store_linux_x86_64");
    abi::emit_store_reg_to_symbol(e, "rax", CMD_MAX_LEN_SYMBOL, 0);
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.label("__rt_cmd_max_len_done_linux_x86_64");
    e.instruction("ret");                                                       // return the limit
}

/// Emits one AArch64 escaper.
///
/// Callee-saved registers survive the libc calls: `x19`/`x20` = source pointer and length,
/// `x21` = source index, `x22` = destination cursor, `x23` = result start, `x24` = index of
/// the quote that closes the open pair (`escapeshellcmd()` only, -1 when none is open).
fn emit_aarch64(e: &mut Emitter, mode: Mode) {
    let s = mode.symbol();
    e.blank();
    e.comment(&format!("--- runtime: {} ---", &s[5..]));
    e.label_global(s);
    e.instruction("sub sp, sp, #64");                                           // allocate the helper frame
    e.instruction("stp x29, x30, [sp, #48]");                                   // save the frame pointer and return address
    e.instruction("add x29, sp, #48");                                          // establish the helper frame pointer
    e.instruction("stp x19, x20, [sp]");                                        // save the callee-saved registers this helper uses
    e.instruction("stp x21, x22, [sp, #16]");                                   // across its libc calls
    e.instruction("stp x23, x24, [sp, #32]");                                   // and its runtime calls
    e.instruction("mov x19, x1");                                               // source pointer
    e.instruction("mov x20, x2");                                               // source length

    // -- a NUL byte is refused before anything else, like Z_PARAM_PATH_STR --
    e.instruction("mov x9, #0");                                                // scan index
    e.label(&format!("{s}_nul"));
    e.instruction("cmp x9, x20");                                               // was every byte scanned?
    e.instruction(&format!("b.hs {s}_nul_done"));                               // the source holds no NUL byte
    e.instruction("ldrb w10, [x19, x9]");                                       // load the next byte
    e.instruction(&format!("cbz w10, {s}_fail_nul"));                           // a NUL byte is a ValueError
    e.instruction("add x9, x9, #1");                                            // advance the scan index
    e.instruction(&format!("b {s}_nul"));                                       // scan the next byte
    e.label(&format!("{s}_nul_done"));

    // -- the source must leave room for two quotes and a NUL within cmd_max_len --
    e.instruction(&format!("bl {CMD_MAX_LEN}"));                                // x0 = cmd_max_len
    e.instruction("sub x9, x0, #3");                                            // the longest accepted source
    e.instruction("cmp x20, x9");                                               // is the source longer?
    e.instruction(&format!("b.hi {s}_fail_input"));                             // yes: a ValueError

    // -- reserve the worst case --
    match mode {
        Mode::Arg => {
            e.instruction("lsl x0, x20, #2");                                   // every byte may become '\'' ...
            e.instruction("add x0, x0, #2");                                    // ... between the two wrapping quotes
        }
        Mode::Cmd => e.instruction("lsl x0, x20, #1"),                          // every byte may gain a backslash
    }
    e.instruction("bl __rt_concat_reserve");                                    // reserve scratch or heap storage for the result
    e.instruction("mov x22, x0");                                               // destination cursor
    e.instruction("mov x23, x0");                                               // result start
    match mode {
        Mode::Arg => {
            e.instruction("mov w10, #39");                                      // the opening single quote
            e.instruction("strb w10, [x22], #1");                               // starts the result
        }
        Mode::Cmd => e.instruction("mov x24, #-1"),                             // no quote pair is open
    }

    // -- classify each position: libc mblen for non-ASCII bytes --
    e.instruction("mov x21, #0");                                               // source index
    e.label(&format!("{s}_loop"));
    e.instruction("cmp x21, x20");                                              // was every byte handled?
    e.instruction(&format!("b.hs {s}_end"));                                    // close the result
    e.instruction("ldrb w10, [x19, x21]");                                      // load the byte at the index
    e.instruction("cmp w10, #0x80");                                            // is it ASCII?
    e.instruction(&format!("b.lo {s}_single"));                                 // ASCII is always a one-byte character
    e.instruction("add x0, x19, x21");                                          // the character starts here
    e.instruction("sub x1, x20, x21");                                          // and may use the rest of the source
    e.bl_c("mblen");                                                            // its length under the active LC_CTYPE
    e.instruction("sxtw x0, w0");                                               // mblen returns a C int
    e.instruction(&format!("tbnz x0, #63, {s}_skip"));                          // an invalid byte is dropped
    e.instruction("cmp x0, #1");                                                // a one-byte character?
    e.instruction(&format!("b.le {s}_single_reload"));                          // goes through the escaping rules
    e.label(&format!("{s}_multibyte"));
    e.instruction("ldrb w10, [x19, x21]");                                      // load a byte of the character
    e.instruction("strb w10, [x22], #1");                                       // copy it unchanged
    e.instruction("add x21, x21, #1");                                          // advance the source index
    e.instruction("subs x0, x0, #1");                                           // one byte fewer to copy
    e.instruction(&format!("b.ne {s}_multibyte"));                              // copy the rest of the character
    e.instruction(&format!("b {s}_loop"));                                      // classify the next position
    e.label(&format!("{s}_single_reload"));
    e.instruction("ldrb w10, [x19, x21]");                                      // reload the byte mblen clobbered
    e.label(&format!("{s}_single"));
    match mode {
        Mode::Arg => emit_arg_rules_aarch64(e, s),
        Mode::Cmd => emit_cmd_rules_aarch64(e, s),
    }
    e.label(&format!("{s}_store"));
    e.instruction("strb w10, [x22], #1");                                       // write the byte itself
    e.label(&format!("{s}_skip"));
    e.instruction("add x21, x21, #1");                                          // advance the source index
    e.instruction(&format!("b {s}_loop"));                                      // classify the next position

    // -- close, bound and publish the result --
    e.label(&format!("{s}_end"));
    if mode == Mode::Arg {
        e.instruction("mov w10, #39");                                          // the closing single quote
        e.instruction("strb w10, [x22], #1");                                   // ends the result
    }
    e.instruction("sub x2, x22, x23");                                          // result length
    abi::emit_load_symbol_to_reg(e, "x9", CMD_MAX_LEN_SYMBOL, 0);
    e.instruction("add x9, x9, #1");                                            // php-src's bound on the escaped length
    e.instruction("cmp x2, x9");                                                // is the result longer?
    e.instruction(&format!("b.hi {s}_fail_result"));                            // yes: a ValueError
    e.instruction("mov x1, x23");                                               // result pointer
    e.instruction("bl __rt_concat_publish");                                    // advance the scratch offset for a scratch-backed result
    e.instruction(&format!("mov x0, #{}", EscapeStatus::Ok as u8));             // report success
    e.instruction(&format!("b {s}_return"));                                    // restore the saved registers
    e.label(&format!("{s}_fail_result"));
    e.instruction("mov x0, x23");                                               // the reservation
    e.instruction("bl __rt_heap_free_safe");                                    // is released when heap-backed; scratch is ignored
    e.instruction(&format!("mov x0, #{}", EscapeStatus::ResultTooLong as u8));  // report the oversized result
    e.instruction(&format!("b {s}_return"));                                    // restore the saved registers
    e.label(&format!("{s}_fail_nul"));
    e.instruction(&format!("mov x0, #{}", EscapeStatus::NulByte as u8));        // report the NUL byte
    e.instruction(&format!("b {s}_return"));                                    // restore the saved registers
    e.label(&format!("{s}_fail_input"));
    e.instruction(&format!("mov x0, #{}", EscapeStatus::InputTooLong as u8));   // report the oversized source
    e.label(&format!("{s}_return"));
    e.instruction("ldp x19, x20, [sp]");                                        // restore the callee-saved registers
    e.instruction("ldp x21, x22, [sp, #16]");                                   // used across the calls
    e.instruction("ldp x23, x24, [sp, #32]");                                   // of this helper
    e.instruction("ldp x29, x30, [sp, #48]");                                   // restore the frame pointer and return address
    e.instruction("add sp, sp, #64");                                           // release the helper frame
    e.instruction("ret");                                                       // return the status and the result
}

/// Emits the AArch64 `escapeshellarg()` rule for the one-byte character in `w10`.
fn emit_arg_rules_aarch64(e: &mut Emitter, s: &str) {
    e.instruction("cmp w10, #39");                                              // a single quote?
    e.instruction(&format!("b.ne {s}_store"));                                  // every other byte is copied
    e.instruction("mov w11, #39");                                              // close the quoted run
    e.instruction("strb w11, [x22], #1");                                       // with a single quote
    e.instruction("mov w11, #92");                                              // then a backslash
    e.instruction("strb w11, [x22], #1");                                       // escapes the quote
    e.instruction("strb w10, [x22], #1");                                       // that follows it
    e.instruction(&format!("b {s}_store"));                                     // and a final quote reopens the run
}

/// Emits the AArch64 `escapeshellcmd()` rules for the one-byte character in `w10`.
fn emit_cmd_rules_aarch64(e: &mut Emitter, s: &str) {
    e.instruction("cmp w10, #34");                                              // a double quote?
    e.instruction(&format!("b.eq {s}_quote"));                                  // quotes are escaped only when unpaired
    e.instruction("cmp w10, #39");                                              // a single quote?
    e.instruction(&format!("b.eq {s}_quote"));                                  // quotes are escaped only when unpaired
    e.instruction("cmp w10, #0xff");                                            // a one-byte 0xFF?
    e.instruction(&format!("b.eq {s}_escape"));                                 // is always escaped
    e.instruction("cmp w10, #0x80");                                            // any other non-ASCII byte?
    e.instruction(&format!("b.hs {s}_store"));                                  // is copied
    e.instruction("cmp w10, #64");                                              // which half of the ASCII bitmap?
    e.instruction(&format!("b.hs {s}_mask_high"));                              // bytes 64 to 127
    abi::emit_load_int_immediate(e, "x11", CMD_MASK_LOW as i64);
    e.instruction(&format!("b {s}_mask_test"));                                 // test the byte's bit
    e.label(&format!("{s}_mask_high"));
    abi::emit_load_int_immediate(e, "x11", CMD_MASK_HIGH as i64);
    e.label(&format!("{s}_mask_test"));
    e.instruction("lsr x11, x11, x10");                                         // the shift uses the byte modulo 64
    e.instruction(&format!("tbz x11, #0, {s}_store"));                          // not a metacharacter: copy it
    e.label(&format!("{s}_escape"));
    e.instruction("mov w11, #92");                                              // a backslash
    e.instruction("strb w11, [x22], #1");                                       // precedes the byte
    e.instruction(&format!("b {s}_store"));                                     // then the byte itself
    e.label(&format!("{s}_quote"));
    e.instruction("cmn x24, #1");                                               // is a quote pair open?
    e.instruction(&format!("b.ne {s}_quote_open"));                             // yes: this quote may close it
    e.instruction("add x9, x21, #1");                                           // look for the same quote after this one
    e.label(&format!("{s}_quote_find"));
    e.instruction("cmp x9, x20");                                               // was the rest of the source searched?
    e.instruction(&format!("b.hs {s}_escape"));                                 // no partner: escape this quote
    e.instruction("ldrb w11, [x19, x9]");                                       // load a later byte
    e.instruction("cmp w11, w10");                                              // the same quote?
    e.instruction(&format!("b.eq {s}_quote_found"));                            // it closes the pair
    e.instruction("add x9, x9, #1");                                            // advance the search
    e.instruction(&format!("b {s}_quote_find"));                                // keep looking
    e.label(&format!("{s}_quote_found"));
    e.instruction("mov x24, x9");                                               // remember the closing quote
    e.instruction(&format!("b {s}_store"));                                     // the opening quote is copied
    e.label(&format!("{s}_quote_open"));
    e.instruction("ldrb w11, [x19, x24]");                                      // the quote that closes the open pair
    e.instruction("cmp w11, w10");                                              // is this the same kind of quote?
    e.instruction(&format!("b.ne {s}_escape"));                                 // the other kind is escaped
    e.instruction("mov x24, #-1");                                              // the pair is closed
    e.instruction(&format!("b {s}_store"));                                     // the closing quote is copied
}

/// Emits one x86_64 SysV escaper.
///
/// Callee-saved registers survive the libc calls: `rbx`/`r12` = source pointer and length,
/// `r13` = source index, `r14` = destination cursor, `r15` = result start. The index of the
/// quote that closes the open pair (`escapeshellcmd()` only, -1 when none) is at `[rbp - 48]`.
fn emit_x86_64(e: &mut Emitter, mode: Mode) {
    let s = mode.symbol();
    let x = "_linux_x86_64";
    e.blank();
    e.comment(&format!("--- runtime: {} ---", &s[5..]));
    e.label_global(s);
    e.instruction("push rbp");                                                  // save the caller frame pointer
    e.instruction("mov rbp, rsp");                                              // establish the helper frame
    e.instruction("push rbx");                                                  // save the callee-saved registers this helper uses
    e.instruction("push r12");                                                  // across its libc calls
    e.instruction("push r13");                                                  // and its runtime calls
    e.instruction("push r14");                                                  // (five pushes plus the slots below
    e.instruction("push r15");                                                  // keep the stack 16-byte aligned)
    e.instruction("sub rsp, 24");                                               // the open-pair slot and padding
    e.instruction("mov rbx, rax");                                              // source pointer
    e.instruction("mov r12, rdx");                                              // source length

    // -- a NUL byte is refused before anything else, like Z_PARAM_PATH_STR --
    e.instruction("xor ecx, ecx");                                              // scan index
    e.label(&format!("{s}_nul{x}"));
    e.instruction("cmp rcx, r12");                                              // was every byte scanned?
    e.instruction(&format!("jae {s}_nul_done{x}"));                             // the source holds no NUL byte
    e.instruction("cmp BYTE PTR [rbx + rcx], 0");                               // is this byte NUL?
    e.instruction(&format!("je {s}_fail_nul{x}"));                              // a NUL byte is a ValueError
    e.instruction("add rcx, 1");                                                // advance the scan index
    e.instruction(&format!("jmp {s}_nul{x}"));                                  // scan the next byte
    e.label(&format!("{s}_nul_done{x}"));

    // -- the source must leave room for two quotes and a NUL within cmd_max_len --
    e.instruction(&format!("call {CMD_MAX_LEN}"));                              // rax = cmd_max_len
    e.instruction("lea rcx, [rax - 3]");                                        // the longest accepted source
    e.instruction("cmp r12, rcx");                                              // is the source longer?
    e.instruction(&format!("ja {s}_fail_input{x}"));                            // yes: a ValueError

    // -- reserve the worst case --
    match mode {
        Mode::Arg => e.instruction("lea rax, [r12 * 4 + 2]"),                   // every byte may become '\'' between two quotes
        Mode::Cmd => e.instruction("lea rax, [r12 + r12]"),                     // every byte may gain a backslash
    }
    e.instruction("call __rt_concat_reserve");                                  // reserve scratch or heap storage for the result
    e.instruction("mov r14, rax");                                              // destination cursor
    e.instruction("mov r15, rax");                                              // result start
    match mode {
        Mode::Arg => {
            e.instruction("mov BYTE PTR [r14], 39");                            // the opening single quote starts the result
            e.instruction("add r14, 1");                                        // advance the destination cursor
        }
        Mode::Cmd => e.instruction("mov QWORD PTR [rbp - 48], -1"),             // no quote pair is open
    }

    // -- classify each position: libc mblen for non-ASCII bytes --
    e.instruction("xor r13d, r13d");                                            // source index
    e.label(&format!("{s}_loop{x}"));
    e.instruction("cmp r13, r12");                                              // was every byte handled?
    e.instruction(&format!("jae {s}_end{x}"));                                  // close the result
    e.instruction("movzx ecx, BYTE PTR [rbx + r13]");                           // load the byte at the index
    e.instruction("cmp ecx, 0x80");                                             // is it ASCII?
    e.instruction(&format!("jb {s}_single{x}"));                                // ASCII is always a one-byte character
    e.instruction("lea rdi, [rbx + r13]");                                      // the character starts here
    e.instruction("mov rsi, r12");                                              // and may use
    e.instruction("sub rsi, r13");                                              // the rest of the source
    e.bl_c("mblen");                                                            // its length under the active LC_CTYPE
    e.instruction("movsxd rax, eax");                                           // mblen returns a C int
    e.instruction("test rax, rax");                                             // an invalid byte?
    e.instruction(&format!("js {s}_skip{x}"));                                  // is dropped
    e.instruction("cmp rax, 1");                                                // a one-byte character?
    e.instruction(&format!("jle {s}_single_reload{x}"));                        // goes through the escaping rules
    e.label(&format!("{s}_multibyte{x}"));
    e.instruction("movzx ecx, BYTE PTR [rbx + r13]");                           // load a byte of the character
    e.instruction("mov BYTE PTR [r14], cl");                                    // copy it unchanged
    e.instruction("add r14, 1");                                                // advance the destination cursor
    e.instruction("add r13, 1");                                                // advance the source index
    e.instruction("sub rax, 1");                                                // one byte fewer to copy
    e.instruction(&format!("jnz {s}_multibyte{x}"));                            // copy the rest of the character
    e.instruction(&format!("jmp {s}_loop{x}"));                                 // classify the next position
    e.label(&format!("{s}_single_reload{x}"));
    e.instruction("movzx ecx, BYTE PTR [rbx + r13]");                           // reload the byte mblen clobbered
    e.label(&format!("{s}_single{x}"));
    match mode {
        Mode::Arg => emit_arg_rules_x86_64(e, s, x),
        Mode::Cmd => emit_cmd_rules_x86_64(e, s, x),
    }
    e.label(&format!("{s}_store{x}"));
    e.instruction("mov BYTE PTR [r14], cl");                                    // write the byte itself
    e.instruction("add r14, 1");                                                // advance the destination cursor
    e.label(&format!("{s}_skip{x}"));
    e.instruction("add r13, 1");                                                // advance the source index
    e.instruction(&format!("jmp {s}_loop{x}"));                                 // classify the next position

    // -- close, bound and publish the result --
    e.label(&format!("{s}_end{x}"));
    if mode == Mode::Arg {
        e.instruction("mov BYTE PTR [r14], 39");                                // the closing single quote ends the result
        e.instruction("add r14, 1");                                            // advance the destination cursor
    }
    e.instruction("mov rdx, r14");                                              // copy the destination cursor
    e.instruction("sub rdx, r15");                                              // result length
    abi::emit_load_symbol_to_reg(e, "rcx", CMD_MAX_LEN_SYMBOL, 0);
    e.instruction("add rcx, 1");                                                // php-src's bound on the escaped length
    e.instruction("cmp rdx, rcx");                                              // is the result longer?
    e.instruction(&format!("ja {s}_fail_result{x}"));                           // yes: a ValueError
    e.instruction("mov rax, r15");                                              // result pointer
    e.instruction("call __rt_concat_publish");                                  // advance the scratch offset for a scratch-backed result
    e.instruction(&format!("mov ecx, {}", EscapeStatus::Ok as u8));             // report success
    e.instruction(&format!("jmp {s}_return{x}"));                               // restore the saved registers
    e.label(&format!("{s}_fail_result{x}"));
    e.instruction("mov rax, r15");                                              // the reservation
    e.instruction("call __rt_heap_free_safe");                                  // is released when heap-backed; scratch is ignored
    e.instruction(&format!("mov ecx, {}", EscapeStatus::ResultTooLong as u8));  // report the oversized result
    e.instruction(&format!("jmp {s}_return{x}"));                               // restore the saved registers
    e.label(&format!("{s}_fail_nul{x}"));
    e.instruction(&format!("mov ecx, {}", EscapeStatus::NulByte as u8));        // report the NUL byte
    e.instruction(&format!("jmp {s}_return{x}"));                               // restore the saved registers
    e.label(&format!("{s}_fail_input{x}"));
    e.instruction(&format!("mov ecx, {}", EscapeStatus::InputTooLong as u8));   // report the oversized source
    e.label(&format!("{s}_return{x}"));
    e.instruction("add rsp, 24");                                               // release the open-pair slot and padding
    e.instruction("pop r15");                                                   // restore the callee-saved registers
    e.instruction("pop r14");                                                   // in reverse order
    e.instruction("pop r13");                                                   // of the pushes
    e.instruction("pop r12");                                                   // at entry
    e.instruction("pop rbx");                                                   // of this helper
    e.instruction("pop rbp");                                                   // restore the caller frame pointer
    e.instruction("ret");                                                       // return the status and the result
}

/// Emits the x86_64 `escapeshellarg()` rule for the one-byte character in `ecx`.
fn emit_arg_rules_x86_64(e: &mut Emitter, s: &str, x: &str) {
    e.instruction("cmp ecx, 39");                                               // a single quote?
    e.instruction(&format!("jne {s}_store{x}"));                                // every other byte is copied
    e.instruction("mov BYTE PTR [r14], 39");                                    // close the quoted run with a single quote
    e.instruction("mov BYTE PTR [r14 + 1], 92");                                // then a backslash
    e.instruction("mov BYTE PTR [r14 + 2], 39");                                // escapes the quote that follows it
    e.instruction("add r14, 3");                                                // advance past the three bytes
    e.instruction(&format!("jmp {s}_store{x}"));                                // and a final quote reopens the run
}

/// Emits the x86_64 `escapeshellcmd()` rules for the one-byte character in `ecx`.
fn emit_cmd_rules_x86_64(e: &mut Emitter, s: &str, x: &str) {
    e.instruction("cmp ecx, 34");                                               // a double quote?
    e.instruction(&format!("je {s}_quote{x}"));                                 // quotes are escaped only when unpaired
    e.instruction("cmp ecx, 39");                                               // a single quote?
    e.instruction(&format!("je {s}_quote{x}"));                                 // quotes are escaped only when unpaired
    e.instruction("cmp ecx, 0xff");                                             // a one-byte 0xFF?
    e.instruction(&format!("je {s}_escape{x}"));                                // is always escaped
    e.instruction("cmp ecx, 0x80");                                             // any other non-ASCII byte?
    e.instruction(&format!("jae {s}_store{x}"));                                // is copied
    abi::emit_load_int_immediate(e, "rax", CMD_MASK_LOW as i64);
    e.instruction("cmp ecx, 64");                                               // which half of the ASCII bitmap?
    e.instruction(&format!("jb {s}_mask_test{x}"));                             // bytes 0 to 63 use the low half
    abi::emit_load_int_immediate(e, "rax", CMD_MASK_HIGH as i64);
    e.label(&format!("{s}_mask_test{x}"));
    e.instruction("bt rax, rcx");                                               // the bit offset is the byte modulo 64
    e.instruction(&format!("jnc {s}_store{x}"));                                // not a metacharacter: copy it
    e.label(&format!("{s}_escape{x}"));
    e.instruction("mov BYTE PTR [r14], 92");                                    // a backslash precedes the byte
    e.instruction("add r14, 1");                                                // advance the destination cursor
    e.instruction(&format!("jmp {s}_store{x}"));                                // then the byte itself
    e.label(&format!("{s}_quote{x}"));
    e.instruction("mov rax, QWORD PTR [rbp - 48]");                             // the quote that closes the open pair
    e.instruction("cmp rax, -1");                                               // is a quote pair open?
    e.instruction(&format!("jne {s}_quote_open{x}"));                           // yes: this quote may close it
    e.instruction("lea rdx, [r13 + 1]");                                        // look for the same quote after this one
    e.label(&format!("{s}_quote_find{x}"));
    e.instruction("cmp rdx, r12");                                              // was the rest of the source searched?
    e.instruction(&format!("jae {s}_escape{x}"));                               // no partner: escape this quote
    e.instruction("cmp BYTE PTR [rbx + rdx], cl");                              // the same quote?
    e.instruction(&format!("je {s}_quote_found{x}"));                           // it closes the pair
    e.instruction("add rdx, 1");                                                // advance the search
    e.instruction(&format!("jmp {s}_quote_find{x}"));                           // keep looking
    e.label(&format!("{s}_quote_found{x}"));
    e.instruction("mov QWORD PTR [rbp - 48], rdx");                             // remember the closing quote
    e.instruction(&format!("jmp {s}_store{x}"));                                // the opening quote is copied
    e.label(&format!("{s}_quote_open{x}"));
    e.instruction("cmp BYTE PTR [rbx + rax], cl");                              // is this the same kind of quote?
    e.instruction(&format!("jne {s}_escape{x}"));                               // the other kind is escaped
    e.instruction("mov QWORD PTR [rbp - 48], -1");                              // the pair is closed
    e.instruction(&format!("jmp {s}_store{x}"));                                // the closing quote is copied
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// Verifies the bitmaps hold exactly php-src's metacharacters and nothing else.
    #[test]
    fn metacharacter_masks_match_php_src() {
        for byte in 0u8..128 {
            let mask = if byte < 64 { CMD_MASK_LOW >> byte } else { CMD_MASK_HIGH >> (byte - 64) };
            assert_eq!(mask & 1 == 1, CMD_METACHARACTERS.contains(&byte), "byte {byte}");
        }
        assert!(!CMD_METACHARACTERS.contains(&b'"') && !CMD_METACHARACTERS.contains(&b'\''));
    }

    /// Verifies every target emits both escapers, classifies through libc `mblen`, reads the
    /// limit through `sysconf` once and releases an oversized reservation.
    #[test]
    fn escapers_are_emitted_on_all_targets() {
        for name in ["macos-aarch64", "linux-aarch64", "linux-x86_64"] {
            let target = Target::parse(name).expect("supported target");
            let mut emitter = Emitter::new(target);
            emit_escapeshell(&mut emitter);
            let assembly = emitter.output();
            for label in ["__rt_cmd_max_len:", "__rt_escapeshellarg:", "__rt_escapeshellcmd:"] {
                assert!(assembly.contains(label), "{name}: {label} missing");
            }
            assert_eq!(assembly.matches("sysconf").count(), 1, "{name}");
            assert_eq!(assembly.matches("mblen").count(), 2, "{name}");
            assert_eq!(assembly.matches("__rt_heap_free_safe").count(), 2, "{name}");
            assert_eq!(assembly.matches("__rt_concat_publish").count(), 2, "{name}");
        }
    }
}
