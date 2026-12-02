//! Purpose:
//! Emits `__rt_fopen_php_url`, the runtime opener for `php://` URLs whose text is
//! only known at run time (or whose spelling the compile-time literal fast path
//! does not recognise, such as `PHP://MEMORY`).
//!
//! Called from:
//! - `__rt_fopen_maybe_phar` (`crate::codegen_support::runtime::io::phar_read`), which
//!   tail-calls this helper when the filename starts with `php://` (ASCII case-insensitive).
//! - `crate::codegen_support::runtime::emitters` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - Mirrors php-src's `php_stream_url_wrap_php` dispatch order and ASCII
//!   case-insensitive matching: `temp` is a prefix match (so `temp/maxmemory:N` is
//!   accepted and the limit ignored), `memory`/`output`/`input`/`stdin`/`stdout`/`stderr`
//!   are exact matches, `fd/N` requires an all-digit descriptor.
//! - `memory` and `temp` open an unlinked temporary file through `__rt_tmpfile`.
//! - Standard streams and `fd/N` return an independently owned `dup()` of the descriptor,
//!   like the literal lowering, so `fclose()` never closes the process's own stdio.
//! - `filter/...` keeps the previous behaviour (falls through to `__rt_fopen`, which
//!   fails with the generic warning); a malformed `fd/` suffix fails with the generic
//!   warning like the literal path; any other name warns `Invalid php:// URL specified`.
//! - Input ABI matches `__rt_fopen`: AArch64 x1/x2 = URL, x3/x4 = mode; x86_64
//!   rax/rdx = URL, rdi/rsi = mode. Output: descriptor, or -1 for PHP false.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// The fixed warning text emitted for an unknown `php://` stream name.
pub(crate) const FOPEN_INVALID_PHP_URL_WARNING: &str = "Warning: fopen(): Invalid php:// URL specified\n";

/// Byte length of the generic `fopen()` failure warning (`_diag_fopen_failed_msg`).
const FOPEN_FAILED_WARNING_LEN: usize = "Warning: fopen(): Failed to open stream\n".len();

/// One `php://` stream name the helper recognises, with its match rule and branch target.
struct PhpUrlKeyword {
    symbol: &'static str,
    len: i64,
    exact: bool,
    target: &'static str,
}

/// Keywords in php-src's dispatch order; `target` is the label suffix taken on a match.
const KEYWORDS: [PhpUrlKeyword; 9] = [
    PhpUrlKeyword { symbol: "_php_url_kw_temp", len: 4, exact: false, target: "temp" },
    PhpUrlKeyword { symbol: "_php_url_kw_memory", len: 6, exact: true, target: "memory" },
    PhpUrlKeyword { symbol: "_php_url_kw_output", len: 6, exact: true, target: "stdout" },
    PhpUrlKeyword { symbol: "_php_url_kw_input", len: 5, exact: true, target: "stdin" },
    PhpUrlKeyword { symbol: "_php_url_kw_stdin", len: 5, exact: true, target: "stdin" },
    PhpUrlKeyword { symbol: "_php_url_kw_stdout", len: 6, exact: true, target: "stdout" },
    PhpUrlKeyword { symbol: "_php_url_kw_stderr", len: 6, exact: true, target: "stderr" },
    PhpUrlKeyword { symbol: "_php_url_kw_fd", len: 3, exact: false, target: "fd" },
    PhpUrlKeyword { symbol: "_php_url_kw_filter", len: 7, exact: false, target: "filter" },
];

/// Emits `__rt_fopen_php_url` for the active target.
pub fn emit_fopen_php_url(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_fopen_php_url_linux_x86_64(emitter);
        return;
    }

    // Frame (64 bytes): [0]=rest ptr [8]=rest len [16]=mode ptr [24]=mode len
    //                   [32]=url ptr [40]=url len [48]=x29 [56]=x30
    emitter.blank();
    emitter.comment("--- runtime: fopen_php_url ---");
    emitter.label_global("__rt_fopen_php_url");
    emitter.instruction("sub sp, sp, #64");                                     // allocate the php:// dispatch frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the helper frame pointer
    emitter.instruction("stp x1, x2, [sp, #32]");                               // keep the full URL for the generic-open fallback
    emitter.instruction("stp x3, x4, [sp, #16]");                               // keep the fopen mode for the generic-open fallback
    emitter.instruction("add x9, x1, #6");                                      // skip the already-matched "php://" scheme
    emitter.instruction("sub x10, x2, #6");                                     // remaining stream-name length
    emitter.instruction("stp x9, x10, [sp, #0]");                               // save the stream name after the scheme

    // -- match the stream name against php-src's keywords in dispatch order --
    for keyword in &KEYWORDS {
        let skip = format!("__rt_fopen_php_url_skip_{}", &keyword.symbol[12..]);
        emitter.instruction("ldp x1, x2, [sp, #0]");                            // reload the stream name pointer and length
        if keyword.exact {
            emitter.instruction(&format!("cmp x2, #{}", keyword.len));          // exact names must have the keyword's length
            emitter.instruction(&format!("b.ne {}", skip));                     // a different length cannot be this keyword
        }
        abi::emit_symbol_address(emitter, "x3", keyword.symbol);
        emitter.instruction(&format!("mov x4, #{}", keyword.len));              // keyword byte length
        emitter.instruction(&format!("mov x5, #{}", keyword.len));              // compare at most the keyword length
        emitter.instruction("bl __rt_strncasecmp");                             // ASCII case-insensitive keyword comparison
        emitter.instruction(&format!("cbz x0, __rt_fopen_php_url_{}", keyword.target)); // matched: open this php:// stream
        if keyword.exact {
            emitter.label(&skip);
        }
    }

    // -- unknown php:// name: php-src warns twice and returns false --
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_invalid_php_url_msg");
    emitter.instruction(&format!("mov x2, #{}", FOPEN_INVALID_PHP_URL_WARNING.len())); // invalid php:// warning byte length
    emitter.instruction("bl __rt_diag_warning");                                // emit or suppress the invalid php:// URL warning
    emitter.label("__rt_fopen_php_url_fail");
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_failed_msg");
    emitter.instruction(&format!("mov x2, #{}", FOPEN_FAILED_WARNING_LEN));     // generic fopen() failure warning byte length
    emitter.instruction("bl __rt_diag_warning");                                // emit or suppress the generic fopen() failure warning
    emitter.instruction("mov x0, #-1");                                         // -1 boxes as PHP false
    emitter.instruction("b __rt_fopen_php_url_ret");                            // share the common epilogue

    // -- standard streams: duplicate the process descriptor --
    emitter.label("__rt_fopen_php_url_stdin");
    emitter.instruction("mov x0, #0");                                          // php://stdin and php://input read descriptor 0
    emitter.instruction("b __rt_fopen_php_url_dup");                            // open an owned duplicate
    emitter.label("__rt_fopen_php_url_stdout");
    emitter.instruction("mov x0, #1");                                          // php://stdout and php://output write descriptor 1
    emitter.instruction("b __rt_fopen_php_url_dup");                            // open an owned duplicate
    emitter.label("__rt_fopen_php_url_stderr");
    emitter.instruction("mov x0, #2");                                          // php://stderr writes descriptor 2
    emitter.instruction("b __rt_fopen_php_url_dup");                            // open an owned duplicate

    // -- php://fd/N: parse an all-digit descriptor number --
    emitter.label("__rt_fopen_php_url_fd");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // reload the stream name pointer and length
    emitter.instruction("add x1, x1, #3");                                      // skip the "fd/" prefix
    emitter.instruction("sub x2, x2, #3");                                      // digit count after the prefix
    emitter.instruction("cbz x2, __rt_fopen_php_url_fail");                     // php://fd/ needs at least one digit
    emitter.instruction("cmp x2, #18");                                         // keep the decimal accumulator within 64 bits
    emitter.instruction("b.hi __rt_fopen_php_url_fail");                        // absurdly long descriptor numbers cannot be open
    emitter.instruction("mov x0, #0");                                          // descriptor accumulator
    emitter.instruction("mov x9, #0");                                          // digit index
    emitter.instruction("mov x11, #10");                                        // decimal base
    emitter.label("__rt_fopen_php_url_fd_loop");
    emitter.instruction("cmp x9, x2");                                          // every digit consumed?
    emitter.instruction("b.hs __rt_fopen_php_url_dup");                         // yes: duplicate the parsed descriptor
    emitter.instruction("ldrb w10, [x1, x9]");                                  // load the next descriptor byte
    emitter.instruction("sub w10, w10, #48");                                   // convert an ASCII digit to its value
    emitter.instruction("cmp w10, #9");                                         // unsigned check catches bytes on both sides of '0'..'9'
    emitter.instruction("b.hi __rt_fopen_php_url_fail");                        // a non-digit makes the fd URL malformed
    emitter.instruction("madd x0, x0, x11, x10");                               // accumulator = accumulator * 10 + digit
    emitter.instruction("add x9, x9, #1");                                      // advance to the next digit
    emitter.instruction("b __rt_fopen_php_url_fd_loop");                        // keep parsing

    emitter.label("__rt_fopen_php_url_dup");
    emitter.bl_c("dup");                                                        // x0 = owned duplicate descriptor (-1 on failure)
    emitter.instruction("sxtw x0, w0");                                         // preserve a negative C int failure for resource boxing
    emitter.instruction("b __rt_fopen_php_url_ret");                            // return the duplicate

    // -- php://filter with a runtime URL keeps the generic open path --
    emitter.label("__rt_fopen_php_url_filter");
    emitter.instruction("ldp x1, x2, [sp, #32]");                               // restore the full URL arguments
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // restore the mode arguments
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the dispatch frame
    emitter.instruction("b __rt_fopen");                                        // tail-call the generic open with the original arguments

    // -- php://memory and php://temp: an unlinked temporary file --
    emitter.label("__rt_fopen_php_url_memory");
    emitter.label("__rt_fopen_php_url_temp");
    emitter.instruction("bl __rt_tmpfile");                                     // x0 = unlinked temp-file descriptor or -1

    emitter.label("__rt_fopen_php_url_ret");
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the dispatch frame
    emitter.instruction("ret");                                                 // return the descriptor or -1
}

/// Emits the Linux x86_64 variant of `__rt_fopen_php_url`.
fn emit_fopen_php_url_linux_x86_64(emitter: &mut Emitter) {
    // Frame (rbp-relative): [-8]=rest ptr [-16]=rest len [-24]=mode ptr [-32]=mode len
    //                       [-40]=url ptr [-48]=url len
    emitter.blank();
    emitter.comment("--- runtime: fopen_php_url ---");
    emitter.label_global("__rt_fopen_php_url");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 48");                                         // reserve aligned dispatch slots
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // keep the full URL pointer for the generic-open fallback
    emitter.instruction("mov QWORD PTR [rbp - 48], rdx");                       // keep the full URL length for the generic-open fallback
    emitter.instruction("mov QWORD PTR [rbp - 24], rdi");                       // keep the fopen mode pointer for the generic-open fallback
    emitter.instruction("mov QWORD PTR [rbp - 32], rsi");                       // keep the fopen mode length for the generic-open fallback
    emitter.instruction("lea r10, [rax + 6]");                                  // skip the already-matched "php://" scheme
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // save the stream name pointer
    emitter.instruction("lea r10, [rdx - 6]");                                  // remaining stream-name length
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // save the stream name length

    // -- match the stream name against php-src's keywords in dispatch order --
    for keyword in &KEYWORDS {
        let skip = format!("__rt_fopen_php_url_skip_{}_x86", &keyword.symbol[12..]);
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // reload the stream name pointer
        emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                   // reload the stream name length
        if keyword.exact {
            emitter.instruction(&format!("cmp rsi, {}", keyword.len));          // exact names must have the keyword's length
            emitter.instruction(&format!("jne {}", skip));                      // a different length cannot be this keyword
        }
        abi::emit_symbol_address(emitter, "rdx", keyword.symbol);
        emitter.instruction(&format!("mov ecx, {}", keyword.len));              // keyword byte length
        emitter.instruction(&format!("mov r8d, {}", keyword.len));              // compare at most the keyword length
        emitter.instruction("call __rt_strncasecmp");                           // ASCII case-insensitive keyword comparison
        emitter.instruction("test rax, rax");                                   // did the keyword match?
        emitter.instruction(&format!("jz __rt_fopen_php_url_{}_x86", keyword.target)); // matched: open this php:// stream
        if keyword.exact {
            emitter.label(&skip);
        }
    }

    // -- unknown php:// name: php-src warns twice and returns false --
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_invalid_php_url_msg");
    emitter.instruction(&format!("mov esi, {}", FOPEN_INVALID_PHP_URL_WARNING.len())); // invalid php:// warning byte length
    emitter.instruction("call __rt_diag_warning");                              // emit or suppress the invalid php:// URL warning
    emitter.label("__rt_fopen_php_url_fail_x86");
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_failed_msg");
    emitter.instruction(&format!("mov esi, {}", FOPEN_FAILED_WARNING_LEN));     // generic fopen() failure warning byte length
    emitter.instruction("call __rt_diag_warning");                              // emit or suppress the generic fopen() failure warning
    emitter.instruction("mov rax, -1");                                         // -1 boxes as PHP false
    emitter.instruction("jmp __rt_fopen_php_url_ret_x86");                      // share the common epilogue

    // -- standard streams: duplicate the process descriptor --
    emitter.label("__rt_fopen_php_url_stdin_x86");
    emitter.instruction("xor eax, eax");                                        // php://stdin and php://input read descriptor 0
    emitter.instruction("jmp __rt_fopen_php_url_dup_x86");                      // open an owned duplicate
    emitter.label("__rt_fopen_php_url_stdout_x86");
    emitter.instruction("mov eax, 1");                                          // php://stdout and php://output write descriptor 1
    emitter.instruction("jmp __rt_fopen_php_url_dup_x86");                      // open an owned duplicate
    emitter.label("__rt_fopen_php_url_stderr_x86");
    emitter.instruction("mov eax, 2");                                          // php://stderr writes descriptor 2
    emitter.instruction("jmp __rt_fopen_php_url_dup_x86");                      // open an owned duplicate

    // -- php://fd/N: parse an all-digit descriptor number --
    emitter.label("__rt_fopen_php_url_fd_x86");
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // reload the stream name pointer
    emitter.instruction("add rsi, 3");                                          // skip the "fd/" prefix
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // reload the stream name length
    emitter.instruction("sub rcx, 3");                                          // digit count after the prefix
    emitter.instruction("jz __rt_fopen_php_url_fail_x86");                      // php://fd/ needs at least one digit
    emitter.instruction("cmp rcx, 18");                                         // keep the decimal accumulator within 64 bits
    emitter.instruction("ja __rt_fopen_php_url_fail_x86");                      // absurdly long descriptor numbers cannot be open
    emitter.instruction("xor eax, eax");                                        // descriptor accumulator
    emitter.instruction("xor r9d, r9d");                                        // digit index
    emitter.label("__rt_fopen_php_url_fd_loop_x86");
    emitter.instruction("cmp r9, rcx");                                         // every digit consumed?
    emitter.instruction("jae __rt_fopen_php_url_dup_x86");                      // yes: duplicate the parsed descriptor
    emitter.instruction("movzx r10d, BYTE PTR [rsi + r9]");                     // load the next descriptor byte
    emitter.instruction("sub r10d, 48");                                        // convert an ASCII digit to its value
    emitter.instruction("cmp r10d, 9");                                         // unsigned check catches bytes on both sides of '0'..'9'
    emitter.instruction("ja __rt_fopen_php_url_fail_x86");                      // a non-digit makes the fd URL malformed
    emitter.instruction("imul rax, rax, 10");                                   // shift the accumulator one decimal place
    emitter.instruction("add rax, r10");                                        // add the new digit
    emitter.instruction("add r9, 1");                                           // advance to the next digit
    emitter.instruction("jmp __rt_fopen_php_url_fd_loop_x86");                  // keep parsing

    emitter.label("__rt_fopen_php_url_dup_x86");
    emitter.instruction("mov rdi, rax");                                        // descriptor to duplicate
    emitter.instruction("call dup");                                            // rax = owned duplicate descriptor (-1 on failure)
    emitter.instruction("movsxd rax, eax");                                     // preserve a negative C int failure for resource boxing
    emitter.instruction("jmp __rt_fopen_php_url_ret_x86");                      // return the duplicate

    // -- php://filter with a runtime URL keeps the generic open path --
    emitter.label("__rt_fopen_php_url_filter_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // restore the full URL pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // restore the full URL length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // restore the mode pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // restore the mode length
    emitter.instruction("add rsp, 48");                                         // release the dispatch slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_fopen");                                      // tail-call the generic open with the original arguments

    // -- php://memory and php://temp: an unlinked temporary file --
    emitter.label("__rt_fopen_php_url_memory_x86");
    emitter.label("__rt_fopen_php_url_temp_x86");
    emitter.instruction("call __rt_tmpfile");                                   // rax = unlinked temp-file descriptor or -1

    emitter.label("__rt_fopen_php_url_ret_x86");
    emitter.instruction("add rsp, 48");                                         // release the dispatch slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the descriptor or -1
}
