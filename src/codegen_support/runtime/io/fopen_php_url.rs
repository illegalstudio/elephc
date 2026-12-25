//! Purpose:
//! Emits `__rt_fopen_php_url`, the opener for every `php://` URL passed to `fopen()`,
//! literal or runtime, except a literal `php://filter/...` (which the compile-time
//! lowering handles).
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
//!   are exact matches, and `fd/N` is parsed like `strtol` (leading whitespace, a sign,
//!   leading zeros; a value past 18 significant digits clamps out of range).
//! - `memory` and `temp` open an unlinked temporary file through `__rt_tmpfile`, then
//!   stamp `_stream_origin[fd]` with the stream kind (bits 0-1: 1 = MEMORY, 2 = TEMP) and
//!   PHP's normalized mode class (bits 2-3: 0 = `rb`, 1 = `w+b`, 2 = `a+b`: any `a` means
//!   append, else any `w` or `+` means read-write), which `stream_get_meta_data()` reads
//!   back. `__rt_tmpfile` itself clears the stamp, so plain `tmpfile()` keeps reporting a
//!   `STDIO` stream. The compile-time literal `php://memory` / `php://temp` lowering also
//!   calls this helper so both spellings share one stamp.
//! - Standard streams and `fd/N` return an independently owned `dup()` of the descriptor,
//!   so `fclose()` never closes the process's own stdio, tagged in `_php_wrapper_fds` (read
//!   without the plain-file greedy `fread()`), and clear any stale `_stream_origin` stamp
//!   left on the reused descriptor number.
//! - `fd/N` mirrors php-src's three failures with its exact warning text: an unparsable
//!   suffix ("must be specified in the form"), N negative or at/above `getdtablesize()`
//!   (which also covers N > INT_MAX, so a huge N never truncates into a valid C int),
//!   and a `dup()` failure, reported with errno and `strerror()`.
//!   While `_stream_open_quiet` is set (a stream wrapper reading `php://fd/N` as its inner
//!   resource, see `stream_inner_sources`), the three failures return -1 silently, as
//!   php's inner opens do.
//! - A runtime `filter/...` URL keeps the previous behaviour (falls through to
//!   `__rt_fopen`, which fails with the generic warning); any other unknown name warns
//!   `Invalid php:// URL specified`.
//! - Input ABI matches `__rt_fopen`: AArch64 x1/x2 = URL, x3/x4 = mode; x86_64
//!   rax/rdx = URL, rdi/rsi = mode. Output: descriptor, or -1 for PHP false.

use crate::codegen_support::fd_tables::{self, FdTable};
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
    PhpUrlKeyword { symbol: "_php_url_kw_output", len: 6, exact: true, target: "output" },
    PhpUrlKeyword { symbol: "_php_url_kw_input", len: 5, exact: true, target: "input" },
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

    // Frame (80 bytes): [0]=rest ptr [8]=rest len [16]=mode ptr [24]=mode len
    //                   [32]=url ptr / origin stamp [40]=url len [48]=fd N / scratch
    //                   [56]=descriptor limit / errno [64]=x29 [72]=x30
    emitter.blank();
    emitter.comment("--- runtime: fopen_php_url ---");
    emitter.label_global("__rt_fopen_php_url");
    emitter.instruction("sub sp, sp, #80");                                     // allocate the php:// dispatch frame
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the helper frame pointer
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

    // -- php://input and php://output report PHP's fixed rb / wb mode, not the one passed --
    emitter.label("__rt_fopen_php_url_input");
    abi::emit_symbol_address(emitter, "x9", "_meta_mode_rb");
    emitter.instruction("mov x10, #2");                                         // length of "rb"
    emitter.instruction("stp x9, x10, [sp, #16]");                              // record "rb" instead of the passed mode
    emitter.instruction("mov x0, #0");                                          // php://input duplicates descriptor 0
    emitter.instruction("b __rt_fopen_php_url_fixed_dup");                      // keep the fixed mode even for a socket
    emitter.label("__rt_fopen_php_url_output");
    abi::emit_symbol_address(emitter, "x9", "_meta_mode_wb");
    emitter.instruction("mov x10, #2");                                         // length of "wb"
    emitter.instruction("stp x9, x10, [sp, #16]");                              // record "wb" instead of the passed mode
    emitter.instruction("mov x0, #1");                                          // php://output duplicates descriptor 1
    emitter.instruction("b __rt_fopen_php_url_fixed_dup");                      // keep the fixed mode even for a socket

    // -- standard streams: duplicate the process descriptor --
    emitter.label("__rt_fopen_php_url_stdin");
    emitter.instruction("mov x0, #0");                                          // php://stdin reads descriptor 0
    emitter.instruction("b __rt_fopen_php_url_dup");                            // open an owned duplicate
    emitter.label("__rt_fopen_php_url_stdout");
    emitter.instruction("mov x0, #1");                                          // php://stdout writes descriptor 1
    emitter.instruction("b __rt_fopen_php_url_dup");                            // open an owned duplicate
    emitter.label("__rt_fopen_php_url_stderr");
    emitter.instruction("mov x0, #2");                                          // php://stderr writes descriptor 2
    emitter.instruction("b __rt_fopen_php_url_dup");                            // open an owned duplicate

    // -- php://fd/N: parse N like php-src's ZEND_STRTOL(start, &end, 10) --
    emitter.label("__rt_fopen_php_url_fd");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // reload the stream name pointer and length
    emitter.instruction("add x1, x1, #3");                                      // skip the "fd/" prefix
    emitter.instruction("sub x2, x2, #3");                                      // bytes after the prefix
    emitter.instruction("mov x9, #0");                                          // scan index
    // -- strtol skips leading isspace() bytes: ' ' and '\t'..'\r' --
    emitter.label("__rt_fopen_php_url_fd_ws");
    emitter.instruction("cmp x9, x2");                                          // nothing but whitespace?
    emitter.instruction("b.hs __rt_fopen_php_url_fd_form");                     // no number at all: php-src's form warning
    emitter.instruction("ldrb w10, [x1, x9]");                                  // load the next byte
    emitter.instruction("cmp w10, #32");                                        // a space?
    emitter.instruction("b.eq __rt_fopen_php_url_fd_ws_next");                  // skip it
    emitter.instruction("sub w11, w10, #9");                                    // map tab..carriage return onto 0..4
    emitter.instruction("cmp w11, #4");                                         // another isspace() byte?
    emitter.instruction("b.hi __rt_fopen_php_url_fd_sign");                     // no: the number starts here
    emitter.label("__rt_fopen_php_url_fd_ws_next");
    emitter.instruction("add x9, x9, #1");                                      // advance past the whitespace
    emitter.instruction("b __rt_fopen_php_url_fd_ws");                          // keep skipping
    // -- an optional sign --
    emitter.label("__rt_fopen_php_url_fd_sign");
    emitter.instruction("mov x12, #0");                                         // negative flag
    emitter.instruction("cmp w10, #0x2b");                                      // '+'?
    emitter.instruction("b.eq __rt_fopen_php_url_fd_signed");                   // consume it
    emitter.instruction("cmp w10, #0x2d");                                      // '-'?
    emitter.instruction("b.ne __rt_fopen_php_url_fd_digits");                   // no sign
    emitter.instruction("mov x12, #1");                                         // remember the minus sign
    emitter.label("__rt_fopen_php_url_fd_signed");
    emitter.instruction("add x9, x9, #1");                                      // advance past the sign
    // -- digits: leading zeros carry no weight; a 19th significant digit overflows --
    emitter.label("__rt_fopen_php_url_fd_digits");
    emitter.instruction("mov x13, x9");                                         // first digit index, to detect an empty number
    emitter.instruction("mov x0, #0");                                          // descriptor accumulator
    emitter.instruction("mov x14, #0");                                         // significant digits seen
    emitter.instruction("mov x15, #0");                                         // overflow flag (strtol would clamp)
    emitter.instruction("mov x11, #10");                                        // decimal base
    emitter.label("__rt_fopen_php_url_fd_loop");
    emitter.instruction("cmp x9, x2");                                          // end of the URL?
    emitter.instruction("b.hs __rt_fopen_php_url_fd_parsed");                   // yes: the whole suffix was a number
    emitter.instruction("ldrb w10, [x1, x9]");                                  // load the next byte
    emitter.instruction("sub w10, w10, #48");                                   // convert an ASCII digit to its value
    emitter.instruction("cmp w10, #9");                                         // unsigned check catches bytes on both sides of '0'..'9'
    emitter.instruction("b.hi __rt_fopen_php_url_fd_form");                     // trailing garbage: php-src's form warning
    emitter.instruction("cbnz x15, __rt_fopen_php_url_fd_next");                // already overflowed: only validate the rest
    emitter.instruction("madd x0, x0, x11, x10");                               // accumulator = accumulator * 10 + digit
    emitter.instruction("cbz x0, __rt_fopen_php_url_fd_next");                  // still leading zeros
    emitter.instruction("add x14, x14, #1");                                    // one more significant digit
    emitter.instruction("cmp x14, #18");                                        // still exact in 64 bits?
    emitter.instruction("b.ls __rt_fopen_php_url_fd_next");                     // yes
    emitter.instruction("mov x15, #1");                                         // strtol clamps: N is out of range either way
    emitter.label("__rt_fopen_php_url_fd_next");
    emitter.instruction("add x9, x9, #1");                                      // advance to the next byte
    emitter.instruction("b __rt_fopen_php_url_fd_loop");                        // keep parsing
    emitter.label("__rt_fopen_php_url_fd_parsed");
    emitter.instruction("cmp x9, x13");                                         // were any digits consumed?
    emitter.instruction("b.eq __rt_fopen_php_url_fd_form");                     // a bare sign is not a number
    emitter.instruction("cbnz x15, __rt_fopen_php_url_fd_range_limit");         // overflowed values are never valid descriptors
    emitter.instruction("cbz x12, __rt_fopen_php_url_fd_check");                // non-negative: range-check, then duplicate
    emitter.instruction("cbz x0, __rt_fopen_php_url_fd_check");                 // -0 is descriptor 0
    // -- negative or overflowed N: fetch the limit, then php-src's range warning --
    emitter.label("__rt_fopen_php_url_fd_range_limit");
    emitter.bl_c("getdtablesize");                                              // w0 = descriptor table size
    emitter.instruction("sxtw x0, w0");                                         // widen the C int limit
    emitter.instruction("str x0, [sp, #56]");                                   // save the limit for the warning text
    emitter.instruction("b __rt_fopen_php_url_fd_range");                       // report it
    // -- unparsable N: "php://fd/ stream must be specified in the form php://fd/<orig fd>" --
    emitter.label("__rt_fopen_php_url_fd_form");
    emit_quiet_fd_failure_aarch64(emitter);
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_url_prefix");
    emitter.instruction("mov x2, #15");                                         // fragment byte length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append this warning fragment
    emitter.instruction("ldp x1, x2, [sp, #32]");                               // the URL exactly as the caller passed it
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the failing URL
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_fd_form_msg");
    emitter.instruction("mov x2, #92");                                         // fragment byte length
    emitter.instruction("bl __rt_diag_warning");                                // finish and dispatch the warning
    emitter.instruction("mov x0, #-1");                                         // -1 boxes as PHP false
    emitter.instruction("b __rt_fopen_php_url_ret");                            // share the common epilogue

    // -- php://fd/N: N must be below getdtablesize(), as php-src checks before dup() --
    emitter.label("__rt_fopen_php_url_fd_check");
    emitter.instruction("str x0, [sp, #48]");                                   // save the parsed descriptor number
    emitter.bl_c("getdtablesize");                                              // w0 = descriptor table size
    emitter.instruction("sxtw x0, w0");                                         // widen the C int limit
    emitter.instruction("str x0, [sp, #56]");                                   // save the limit for the warning text
    emitter.instruction("ldr x9, [sp, #48]");                                   // reload the parsed descriptor number
    emitter.instruction("cmp x9, x0");                                          // is N inside the descriptor table? (also rejects N > INT_MAX)
    emitter.instruction("b.hs __rt_fopen_php_url_fd_range");                    // out-of-range descriptor numbers cannot be duplicated
    emitter.instruction("mov x0, x9");                                          // descriptor to duplicate
    emitter.bl_c("dup");                                                        // x0 = owned duplicate descriptor (-1 on failure)
    emitter.instruction("sxtw x0, w0");                                         // preserve a negative C int failure
    emitter.instruction("cmp x0, #0");                                          // did dup() succeed?
    emitter.instruction("b.ge __rt_fopen_php_url_dup_ok");                      // yes: return the owned duplicate
    emit_quiet_fd_failure_aarch64(emitter);

    // -- dup() failed: "Error duping file descriptor N; possibly it doesn't exist: [errno]: text" --
    let errno_fn = if emitter.platform == crate::codegen_support::platform::Platform::MacOS { "__error" } else { "__errno_location" };
    emitter.bl_c(errno_fn);                                                     // x0 = address of the thread-local errno
    emitter.instruction("ldr w9, [x0]");                                        // errno set by the failed dup()
    emitter.instruction("str x9, [sp, #56]");                                   // keep errno across the warning fragments
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_url_prefix");
    emitter.instruction("mov x2, #15");                                         // fragment byte length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append this warning fragment
    emitter.instruction("ldp x1, x2, [sp, #32]");                               // the URL exactly as the caller passed it
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the failing URL
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_fd_dup_msg");
    emitter.instruction("mov x2, #55");                                         // fragment byte length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append this warning fragment
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload the number to print
    emitter.instruction("bl __rt_itoa");                                        // x1/x2 = decimal text
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the decimal text
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_fd_dup_mid");
    emitter.instruction("mov x2, #30");                                         // fragment byte length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append this warning fragment
    emitter.instruction("ldr x0, [sp, #56]");                                   // reload the number to print
    emitter.instruction("bl __rt_itoa");                                        // x1/x2 = decimal text
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the decimal text
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_fd_dup_sep");
    emitter.instruction("mov x2, #3");                                          // fragment byte length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append this warning fragment
    emitter.instruction("ldr x0, [sp, #56]");                                   // errno to describe
    emitter.bl_c("strerror");                                                   // x0 = C string describing errno
    emitter.instruction("str x0, [sp, #48]");                                   // keep the description pointer across strlen()
    emitter.bl_c("strlen");                                                     // x0 = description byte length
    emitter.instruction("mov x2, x0");                                          // fragment byte length
    emitter.instruction("ldr x1, [sp, #48]");                                   // description pointer
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the errno description
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_nl");
    emitter.instruction("mov x2, #1");                                          // the warning ends with a newline
    emitter.instruction("bl __rt_diag_warning");                                // finish and dispatch the warning
    emitter.instruction("mov x0, #-1");                                         // -1 boxes as PHP false
    emitter.instruction("b __rt_fopen_php_url_ret");                            // share the common epilogue

    // -- N too large: "The file descriptors must be non-negative numbers smaller than LIMIT" --
    emitter.label("__rt_fopen_php_url_fd_range");
    emit_quiet_fd_failure_aarch64(emitter);
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_url_prefix");
    emitter.instruction("mov x2, #15");                                         // fragment byte length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append this warning fragment
    emitter.instruction("ldp x1, x2, [sp, #32]");                               // the URL exactly as the caller passed it
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the failing URL
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_fd_range_msg");
    emitter.instruction("mov x2, #89");                                         // fragment byte length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append this warning fragment
    emitter.instruction("ldr x0, [sp, #56]");                                   // reload the number to print
    emitter.instruction("bl __rt_itoa");                                        // x1/x2 = decimal text
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the decimal text
    abi::emit_symbol_address(emitter, "x1", "_diag_fopen_nl");
    emitter.instruction("mov x2, #1");                                          // the warning ends with a newline
    emitter.instruction("bl __rt_diag_warning");                                // finish and dispatch the warning
    emitter.instruction("mov x0, #-1");                                         // -1 boxes as PHP false
    emitter.instruction("b __rt_fopen_php_url_ret");                            // share the common epilogue

    // -- standard streams: an owned duplicate that carries no stale php:// origin --
    emit_dup_aarch64(emitter, "__rt_fopen_php_url_dup", "__rt_fd_record_mode");
    emit_dup_aarch64(emitter, "__rt_fopen_php_url_fixed_dup", "__rt_fd_record_mode_fixed");

    // -- php://filter with a runtime URL keeps the generic open path --
    emitter.label("__rt_fopen_php_url_filter");
    emitter.instruction("ldp x1, x2, [sp, #32]");                               // restore the full URL arguments
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // restore the mode arguments
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the dispatch frame
    emitter.instruction("b __rt_fopen");                                        // tail-call the generic open with the original arguments

    // -- php://memory and php://temp: temp file plus an origin stamp --
    emitter.label("__rt_fopen_php_url_memory");
    emitter.instruction("mov x12, #1");                                         // origin kind 1 = MEMORY
    emitter.instruction("b __rt_fopen_php_url_memtemp");                        // share the memory/temp open path
    emitter.label("__rt_fopen_php_url_temp");
    emitter.instruction("mov x12, #2");                                         // origin kind 2 = TEMP
    emitter.label("__rt_fopen_php_url_memtemp");
    emitter.instruction("ldp x3, x4, [sp, #16]");                               // reload the fopen mode pointer and length
    emitter.instruction("mov x9, #0");                                          // mode byte index
    emitter.instruction("mov x10, #0");                                         // mode class 0 = read-only "rb"
    emitter.label("__rt_fopen_php_url_mode_loop");
    emitter.instruction("cmp x9, x4");                                          // every mode byte inspected?
    emitter.instruction("b.hs __rt_fopen_php_url_mode_done");                   // yes: the mode class is final
    emitter.instruction("ldrb w11, [x3, x9]");                                  // load the next mode byte
    emitter.instruction("add x9, x9, #1");                                      // advance past it
    emitter.instruction("cmp w11, #0x61");                                      // 'a' selects php-src's append mode
    emitter.instruction("b.eq __rt_fopen_php_url_mode_append");                 // append wins over every other flag
    emitter.instruction("cmp w11, #0x77");                                      // 'w' makes the stream read-write
    emitter.instruction("b.eq __rt_fopen_php_url_mode_rw");                     // record the read-write class
    emitter.instruction("cmp w11, #0x2b");                                      // '+' makes the stream read-write
    emitter.instruction("b.ne __rt_fopen_php_url_mode_loop");                   // other bytes do not change the class
    emitter.label("__rt_fopen_php_url_mode_rw");
    emitter.instruction("mov x10, #1");                                         // mode class 1 = "w+b"
    emitter.instruction("b __rt_fopen_php_url_mode_loop");                      // keep looking for an append flag
    emitter.label("__rt_fopen_php_url_mode_append");
    emitter.instruction("mov x10, #2");                                         // mode class 2 = "a+b"
    emitter.label("__rt_fopen_php_url_mode_done");
    emitter.instruction("orr x12, x12, x10, lsl #2");                           // origin stamp = kind | mode class << 2
    emitter.instruction("str x12, [sp, #32]");                                  // keep the stamp across the temp-file call
    emitter.instruction("bl __rt_tmpfile");                                     // x0 = unlinked temp-file descriptor or -1
    emitter.instruction("cmp x0, #0");                                          // did the temp file open?
    emitter.instruction("b.lt __rt_fopen_php_url_ret");                         // failure returns -1 unchanged
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::StreamOrigin, "x0", "x9");
    emitter.instruction("ldr x12, [sp, #32]");                                  // reload the origin stamp saved before the temp-file call
    emitter.instruction("strb w12, [x9]");                                      // _stream_origin[fd] = kind and mode class

    emitter.label("__rt_fopen_php_url_ret");
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the dispatch frame
    emitter.instruction("ret");                                                 // return the descriptor or -1
    emitter.label("__rt_fopen_php_url_quiet_fail");
    emitter.instruction("mov x0, #-1");                                         // a quiet inner open fails without a warning
    emitter.instruction("b __rt_fopen_php_url_ret");                            // share the common epilogue
}

/// Emits the Linux x86_64 variant of `__rt_fopen_php_url`.
fn emit_fopen_php_url_linux_x86_64(emitter: &mut Emitter) {
    // Frame (rbp-relative): [-8]=rest ptr [-16]=rest len [-24]=mode ptr [-32]=mode len
    //                       [-40]=url ptr / origin stamp [-48]=url len
    //                       [-56]=fd N / scratch [-64]=descriptor limit / errno
    emitter.blank();
    emitter.comment("--- runtime: fopen_php_url ---");
    emitter.label_global("__rt_fopen_php_url");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 64");                                         // reserve aligned dispatch slots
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

    // -- php://input and php://output report PHP's fixed rb / wb mode, not the one passed --
    emitter.label("__rt_fopen_php_url_input_x86");
    abi::emit_symbol_address(emitter, "r10", "_meta_mode_rb");
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // record "rb" instead of the passed mode
    emitter.instruction("mov QWORD PTR [rbp - 32], 2");                         // length of "rb"
    emitter.instruction("xor eax, eax");                                        // php://input duplicates descriptor 0
    emitter.instruction("jmp __rt_fopen_php_url_fixed_dup_x86");                // keep the fixed mode even for a socket
    emitter.label("__rt_fopen_php_url_output_x86");
    abi::emit_symbol_address(emitter, "r10", "_meta_mode_wb");
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // record "wb" instead of the passed mode
    emitter.instruction("mov QWORD PTR [rbp - 32], 2");                         // length of "wb"
    emitter.instruction("mov eax, 1");                                          // php://output duplicates descriptor 1
    emitter.instruction("jmp __rt_fopen_php_url_fixed_dup_x86");                // keep the fixed mode even for a socket

    // -- standard streams: duplicate the process descriptor --
    emitter.label("__rt_fopen_php_url_stdin_x86");
    emitter.instruction("xor eax, eax");                                        // php://stdin reads descriptor 0
    emitter.instruction("jmp __rt_fopen_php_url_dup_x86");                      // open an owned duplicate
    emitter.label("__rt_fopen_php_url_stdout_x86");
    emitter.instruction("mov eax, 1");                                          // php://stdout writes descriptor 1
    emitter.instruction("jmp __rt_fopen_php_url_dup_x86");                      // open an owned duplicate
    emitter.label("__rt_fopen_php_url_stderr_x86");
    emitter.instruction("mov eax, 2");                                          // php://stderr writes descriptor 2
    emitter.instruction("jmp __rt_fopen_php_url_dup_x86");                      // open an owned duplicate

    // -- php://fd/N: parse N like php-src's ZEND_STRTOL(start, &end, 10) --
    emitter.label("__rt_fopen_php_url_fd_x86");
    emitter.instruction("mov rsi, QWORD PTR [rbp - 8]");                        // reload the stream name pointer
    emitter.instruction("add rsi, 3");                                          // skip the "fd/" prefix
    emitter.instruction("mov rcx, QWORD PTR [rbp - 16]");                       // reload the stream name length
    emitter.instruction("sub rcx, 3");                                          // bytes after the prefix
    emitter.instruction("xor r9d, r9d");                                        // scan index
    // -- strtol skips leading isspace() bytes: ' ' and '\t'..'\r' --
    emitter.label("__rt_fopen_php_url_fd_ws_x86");
    emitter.instruction("cmp r9, rcx");                                         // nothing but whitespace?
    emitter.instruction("jae __rt_fopen_php_url_fd_form_x86");                  // no number at all: php-src's form warning
    emitter.instruction("movzx r10d, BYTE PTR [rsi + r9]");                     // load the next byte
    emitter.instruction("cmp r10d, 32");                                        // a space?
    emitter.instruction("je __rt_fopen_php_url_fd_ws_next_x86");                // skip it
    emitter.instruction("lea r11d, [r10 - 9]");                                 // map tab..carriage return onto 0..4
    emitter.instruction("cmp r11d, 4");                                         // another isspace() byte?
    emitter.instruction("ja __rt_fopen_php_url_fd_sign_x86");                   // no: the number starts here
    emitter.label("__rt_fopen_php_url_fd_ws_next_x86");
    emitter.instruction("add r9, 1");                                           // advance past the whitespace
    emitter.instruction("jmp __rt_fopen_php_url_fd_ws_x86");                    // keep skipping
    // -- an optional sign --
    emitter.label("__rt_fopen_php_url_fd_sign_x86");
    emitter.instruction("xor r8d, r8d");                                        // negative flag
    emitter.instruction("cmp r10d, 0x2b");                                      // '+'?
    emitter.instruction("je __rt_fopen_php_url_fd_signed_x86");                 // consume it
    emitter.instruction("cmp r10d, 0x2d");                                      // '-'?
    emitter.instruction("jne __rt_fopen_php_url_fd_digits_x86");                // no sign
    emitter.instruction("mov r8d, 1");                                          // remember the minus sign
    emitter.label("__rt_fopen_php_url_fd_signed_x86");
    emitter.instruction("add r9, 1");                                           // advance past the sign
    // -- digits: leading zeros carry no weight; a 19th significant digit overflows --
    emitter.label("__rt_fopen_php_url_fd_digits_x86");
    emitter.instruction("mov rdi, r9");                                         // first digit index, to detect an empty number
    emitter.instruction("xor eax, eax");                                        // descriptor accumulator
    emitter.instruction("xor r11d, r11d");                                      // significant digits seen
    emitter.instruction("xor edx, edx");                                        // overflow flag (strtol would clamp)
    emitter.label("__rt_fopen_php_url_fd_loop_x86");
    emitter.instruction("cmp r9, rcx");                                         // end of the URL?
    emitter.instruction("jae __rt_fopen_php_url_fd_parsed_x86");                // yes: the whole suffix was a number
    emitter.instruction("movzx r10d, BYTE PTR [rsi + r9]");                     // load the next byte
    emitter.instruction("sub r10d, 48");                                        // convert an ASCII digit to its value
    emitter.instruction("cmp r10d, 9");                                         // unsigned check catches bytes on both sides of '0'..'9'
    emitter.instruction("ja __rt_fopen_php_url_fd_form_x86");                   // trailing garbage: php-src's form warning
    emitter.instruction("test edx, edx");                                       // already overflowed?
    emitter.instruction("jnz __rt_fopen_php_url_fd_next_x86");                  // only validate the rest
    emitter.instruction("imul rax, rax, 10");                                   // shift the accumulator one decimal place
    emitter.instruction("add rax, r10");                                        // add the new digit
    emitter.instruction("test rax, rax");                                       // still leading zeros?
    emitter.instruction("jz __rt_fopen_php_url_fd_next_x86");                   // zeros carry no weight
    emitter.instruction("add r11, 1");                                          // one more significant digit
    emitter.instruction("cmp r11, 18");                                         // still exact in 64 bits?
    emitter.instruction("jbe __rt_fopen_php_url_fd_next_x86");                  // yes
    emitter.instruction("mov edx, 1");                                          // strtol clamps: N is out of range either way
    emitter.label("__rt_fopen_php_url_fd_next_x86");
    emitter.instruction("add r9, 1");                                           // advance to the next byte
    emitter.instruction("jmp __rt_fopen_php_url_fd_loop_x86");                  // keep parsing
    emitter.label("__rt_fopen_php_url_fd_parsed_x86");
    emitter.instruction("cmp r9, rdi");                                         // were any digits consumed?
    emitter.instruction("je __rt_fopen_php_url_fd_form_x86");                   // a bare sign is not a number
    emitter.instruction("test edx, edx");                                       // overflowed?
    emitter.instruction("jnz __rt_fopen_php_url_fd_range_limit_x86");           // overflowed values are never valid descriptors
    emitter.instruction("test r8d, r8d");                                       // negative?
    emitter.instruction("jz __rt_fopen_php_url_fd_check_x86");                  // non-negative: range-check, then duplicate
    emitter.instruction("test rax, rax");                                       // -0?
    emitter.instruction("jz __rt_fopen_php_url_fd_check_x86");                  // -0 is descriptor 0
    // -- negative or overflowed N: fetch the limit, then php-src's range warning --
    emitter.label("__rt_fopen_php_url_fd_range_limit_x86");
    emitter.instruction("call getdtablesize");                                  // eax = descriptor table size
    emitter.instruction("movsxd rax, eax");                                     // widen the C int limit
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // save the limit for the warning text
    emitter.instruction("jmp __rt_fopen_php_url_fd_range_x86");                 // report it
    // -- unparsable N: "php://fd/ stream must be specified in the form php://fd/<orig fd>" --
    emitter.label("__rt_fopen_php_url_fd_form_x86");
    emit_quiet_fd_failure_x86_64(emitter);
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_url_prefix");
    emitter.instruction("mov esi, 15");                                         // fragment byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append this warning fragment
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // the URL exactly as the caller passed it
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // URL byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the failing URL
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_fd_form_msg");
    emitter.instruction("mov esi, 92");                                         // fragment byte length
    emitter.instruction("call __rt_diag_warning");                              // finish and dispatch the warning
    emitter.instruction("mov rax, -1");                                         // -1 boxes as PHP false
    emitter.instruction("jmp __rt_fopen_php_url_ret_x86");                      // share the common epilogue

    // -- php://fd/N: N must be below getdtablesize(), as php-src checks before dup() --
    emitter.label("__rt_fopen_php_url_fd_check_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // save the parsed descriptor number
    emitter.instruction("call getdtablesize");                                  // eax = descriptor table size
    emitter.instruction("movsxd rax, eax");                                     // widen the C int limit
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // save the limit for the warning text
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // reload the parsed descriptor number
    emitter.instruction("cmp rdi, rax");                                        // is N inside the descriptor table? (also rejects N > INT_MAX)
    emitter.instruction("jae __rt_fopen_php_url_fd_range_x86");                 // out-of-range descriptor numbers cannot be duplicated
    emitter.instruction("call dup");                                            // rax = owned duplicate descriptor (-1 on failure)
    emitter.instruction("movsxd rax, eax");                                     // preserve a negative C int failure
    emitter.instruction("test rax, rax");                                       // did dup() succeed?
    emitter.instruction("jns __rt_fopen_php_url_dup_ok_x86");                   // yes: return the owned duplicate
    emit_quiet_fd_failure_x86_64(emitter);

    // -- dup() failed: "Error duping file descriptor N; possibly it doesn't exist: [errno]: text" --
    emitter.instruction("call __errno_location");                               // rax = address of the thread-local errno
    emitter.instruction("movsxd rax, DWORD PTR [rax]");                         // errno set by the failed dup()
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // keep errno across the warning fragments
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_url_prefix");
    emitter.instruction("mov esi, 15");                                         // fragment byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append this warning fragment
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // the URL exactly as the caller passed it
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // URL byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the failing URL
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_fd_dup_msg");
    emitter.instruction("mov esi, 55");                                         // fragment byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append this warning fragment
    emitter.instruction("mov rax, QWORD PTR [rbp - 56]");                       // reload the number to print
    emitter.instruction("call __rt_itoa");                                      // rax/rdx = decimal text
    emitter.instruction("mov rdi, rax");                                        // decimal text pointer
    emitter.instruction("mov rsi, rdx");                                        // decimal text length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the decimal text
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_fd_dup_mid");
    emitter.instruction("mov esi, 30");                                         // fragment byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append this warning fragment
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // reload the number to print
    emitter.instruction("call __rt_itoa");                                      // rax/rdx = decimal text
    emitter.instruction("mov rdi, rax");                                        // decimal text pointer
    emitter.instruction("mov rsi, rdx");                                        // decimal text length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the decimal text
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_fd_dup_sep");
    emitter.instruction("mov esi, 3");                                          // fragment byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append this warning fragment
    emitter.instruction("mov rdi, QWORD PTR [rbp - 64]");                       // errno to describe
    emitter.instruction("call strerror");                                       // rax = C string describing errno
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // keep the description pointer across strlen()
    emitter.instruction("mov rdi, rax");                                        // measure the description
    emitter.instruction("call strlen");                                         // rax = description byte length
    emitter.instruction("mov rsi, rax");                                        // fragment byte length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 56]");                       // description pointer
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the errno description
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_nl");
    emitter.instruction("mov esi, 1");                                          // the warning ends with a newline
    emitter.instruction("call __rt_diag_warning");                              // finish and dispatch the warning
    emitter.instruction("mov rax, -1");                                         // -1 boxes as PHP false
    emitter.instruction("jmp __rt_fopen_php_url_ret_x86");                      // share the common epilogue

    // -- N too large: "The file descriptors must be non-negative numbers smaller than LIMIT" --
    emitter.label("__rt_fopen_php_url_fd_range_x86");
    emit_quiet_fd_failure_x86_64(emitter);
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_url_prefix");
    emitter.instruction("mov esi, 15");                                         // fragment byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append this warning fragment
    emitter.instruction("mov rdi, QWORD PTR [rbp - 40]");                       // the URL exactly as the caller passed it
    emitter.instruction("mov rsi, QWORD PTR [rbp - 48]");                       // URL byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the failing URL
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_fd_range_msg");
    emitter.instruction("mov esi, 89");                                         // fragment byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append this warning fragment
    emitter.instruction("mov rax, QWORD PTR [rbp - 64]");                       // reload the number to print
    emitter.instruction("call __rt_itoa");                                      // rax/rdx = decimal text
    emitter.instruction("mov rdi, rax");                                        // decimal text pointer
    emitter.instruction("mov rsi, rdx");                                        // decimal text length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the decimal text
    abi::emit_symbol_address(emitter, "rdi", "_diag_fopen_nl");
    emitter.instruction("mov esi, 1");                                          // the warning ends with a newline
    emitter.instruction("call __rt_diag_warning");                              // finish and dispatch the warning
    emitter.instruction("mov rax, -1");                                         // -1 boxes as PHP false
    emitter.instruction("jmp __rt_fopen_php_url_ret_x86");                      // share the common epilogue

    // -- standard streams: an owned duplicate that carries no stale php:// origin --
    emit_dup_x86_64(emitter, "__rt_fopen_php_url_dup", "__rt_fd_record_mode");
    emit_dup_x86_64(emitter, "__rt_fopen_php_url_fixed_dup", "__rt_fd_record_mode_fixed");

    // -- php://filter with a runtime URL keeps the generic open path --
    emitter.label("__rt_fopen_php_url_filter_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // restore the full URL pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // restore the full URL length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // restore the mode pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // restore the mode length
    emitter.instruction("add rsp, 64");                                         // release the dispatch slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_fopen");                                      // tail-call the generic open with the original arguments

    // -- php://memory and php://temp: temp file plus an origin stamp --
    emitter.label("__rt_fopen_php_url_memory_x86");
    emitter.instruction("mov r11d, 1");                                         // origin kind 1 = MEMORY
    emitter.instruction("jmp __rt_fopen_php_url_memtemp_x86");                  // share the memory/temp open path
    emitter.label("__rt_fopen_php_url_temp_x86");
    emitter.instruction("mov r11d, 2");                                         // origin kind 2 = TEMP
    emitter.label("__rt_fopen_php_url_memtemp_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload the fopen mode pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // reload the fopen mode length
    emitter.instruction("xor r9d, r9d");                                        // mode byte index
    emitter.instruction("xor r10d, r10d");                                      // mode class 0 = read-only "rb"
    emitter.label("__rt_fopen_php_url_mode_loop_x86");
    emitter.instruction("cmp r9, rsi");                                         // every mode byte inspected?
    emitter.instruction("jae __rt_fopen_php_url_mode_done_x86");                // yes: the mode class is final
    emitter.instruction("movzx ecx, BYTE PTR [rdi + r9]");                      // load the next mode byte
    emitter.instruction("add r9, 1");                                           // advance past it
    emitter.instruction("cmp ecx, 0x61");                                       // 'a' selects php-src's append mode
    emitter.instruction("je __rt_fopen_php_url_mode_append_x86");               // append wins over every other flag
    emitter.instruction("cmp ecx, 0x77");                                       // 'w' makes the stream read-write
    emitter.instruction("je __rt_fopen_php_url_mode_rw_x86");                   // record the read-write class
    emitter.instruction("cmp ecx, 0x2b");                                       // '+' makes the stream read-write
    emitter.instruction("jne __rt_fopen_php_url_mode_loop_x86");                // other bytes do not change the class
    emitter.label("__rt_fopen_php_url_mode_rw_x86");
    emitter.instruction("mov r10d, 1");                                         // mode class 1 = "w+b"
    emitter.instruction("jmp __rt_fopen_php_url_mode_loop_x86");                // keep looking for an append flag
    emitter.label("__rt_fopen_php_url_mode_append_x86");
    emitter.instruction("mov r10d, 2");                                         // mode class 2 = "a+b"
    emitter.label("__rt_fopen_php_url_mode_done_x86");
    emitter.instruction("shl r10, 2");                                          // move the mode class above the kind bits
    emitter.instruction("or r11, r10");                                         // origin stamp = kind | mode class << 2
    emitter.instruction("mov QWORD PTR [rbp - 40], r11");                       // keep the stamp across the temp-file call
    emitter.instruction("call __rt_tmpfile");                                   // rax = unlinked temp-file descriptor or -1
    emitter.instruction("test rax, rax");                                       // did the temp file open?
    emitter.instruction("js __rt_fopen_php_url_ret_x86");                       // failure returns -1 unchanged
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::StreamOrigin, "rax", "r10");
    emitter.instruction("mov r11, QWORD PTR [rbp - 40]");                       // reload the origin stamp saved before the temp-file call
    emitter.instruction("mov BYTE PTR [r10], r11b");                            // _stream_origin[fd] = kind and mode class

    emitter.label("__rt_fopen_php_url_ret_x86");
    emitter.instruction("add rsp, 64");                                         // release the dispatch slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the descriptor or -1
    emitter.label("__rt_fopen_php_url_quiet_fail_x86");
    emitter.instruction("mov rax, -1");                                         // a quiet inner open fails without a warning
    emitter.instruction("jmp __rt_fopen_php_url_ret_x86");                      // share the common epilogue
}

/// Emits the AArch64 check at the top of each `fd/N` failure: when a stream wrapper opens
/// this URL as its inner resource (`_stream_open_quiet` set), php reports nothing, so the
/// helper returns -1 without its warning.
fn emit_quiet_fd_failure_aarch64(emitter: &mut Emitter) {
    abi::emit_symbol_address(emitter, "x9", "_stream_open_quiet");
    emitter.instruction("ldr x9, [x9]");                                        // is this a wrapper's quiet inner open?
    emitter.instruction("cbnz x9, __rt_fopen_php_url_quiet_fail");              // yes: fail without the warning
}

/// Emits the x86_64 twin of `emit_quiet_fd_failure_aarch64`.
fn emit_quiet_fd_failure_x86_64(emitter: &mut Emitter) {
    abi::emit_load_symbol_to_reg(emitter, "r10", "_stream_open_quiet", 0);
    emitter.instruction("test r10, r10");                                       // is this a wrapper's quiet inner open?
    emitter.instruction("jnz __rt_fopen_php_url_quiet_fail_x86");               // yes: fail without the warning
}

/// Emits an AArch64 standard-stream duplicate path at `prefix`: `dup()` the descriptor in x0,
/// tag the copy as a php:// wrapper stream with no php:// origin, and record its mode from the
/// frame through `record` (`__rt_fd_record_mode`, or `__rt_fd_record_mode_fixed` for
/// php://input and php://output). `{prefix}_ok` takes an already-owned descriptor.
fn emit_dup_aarch64(emitter: &mut Emitter, prefix: &str, record: &str) {
    emitter.label(prefix);
    emitter.bl_c("dup");                                                        // x0 = owned duplicate descriptor (-1 on failure)
    emitter.instruction("sxtw x0, w0");                                         // preserve a negative C int failure for resource boxing
    emitter.label(&format!("{prefix}_ok"));
    emitter.instruction("cmp x0, #0");                                          // did the duplicate open?
    emitter.instruction("b.lt __rt_fopen_php_url_ret");                         // failure returns -1 unchanged
    // -- tag the duplicate as a php:// wrapper stream: PHP reads it without the plain-file
    //    greedy fread(), so a short read must not set EOF --
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::PhpWrapperFds, "x0", "x9");
    emitter.instruction("mov w10, #1");                                         // php:// wrapper marker value
    emitter.instruction("strb w10, [x9]");                                      // _php_wrapper_fds[fd] = 1
    fd_tables::emit_fd_slot_address(emitter, FdTable::StreamOrigin, "x0", "x9", "x10");
    emitter.instruction("strb wzr, [x9]");                                      // a reused descriptor number must not inherit MEMORY/TEMP
    emitter.instruction("bl __rt_ra_retire_fd");                                // a recycled fd number must not serve stale filtered bytes (x0 = fd kept)
    emitter.instruction("ldp x1, x2, [sp, #16]");                               // mode reported by stream_get_meta_data(): as passed, or the fixed rb / wb
    emitter.instruction(&format!("bl {record}"));                               // record it for this descriptor (x0 = fd kept)
    emitter.instruction("b __rt_fopen_php_url_ret");                            // return the duplicate
}

/// Emits the x86_64 variant of [`emit_dup_aarch64`] at `{prefix}_x86`, with the descriptor
/// in rax and the mode pair at `[rbp - 24]` / `[rbp - 32]`.
fn emit_dup_x86_64(emitter: &mut Emitter, prefix: &str, record: &str) {
    emitter.label(&format!("{prefix}_x86"));
    emitter.instruction("mov rdi, rax");                                        // descriptor to duplicate
    emitter.instruction("call dup");                                            // rax = owned duplicate descriptor (-1 on failure)
    emitter.instruction("movsxd rax, eax");                                     // preserve a negative C int failure for resource boxing
    emitter.label(&format!("{prefix}_ok_x86"));
    emitter.instruction("test rax, rax");                                       // did the duplicate open?
    emitter.instruction("js __rt_fopen_php_url_ret_x86");                       // failure returns -1 unchanged
    // -- tag the duplicate as a php:// wrapper stream: PHP reads it without the plain-file
    //    greedy fread(), so a short read must not set EOF --
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::PhpWrapperFds, "rax", "r9");
    emitter.instruction("mov BYTE PTR [r9], 1");                                // _php_wrapper_fds[fd] = 1
    fd_tables::emit_fd_slot_address(emitter, FdTable::StreamOrigin, "rax", "r10", "r11");
    emitter.instruction("mov BYTE PTR [r10], 0");                               // a reused descriptor number must not inherit MEMORY/TEMP
    emitter.instruction("mov rdi, rax");                                        // pass the duplicate to the retire helper
    emitter.instruction("call __rt_ra_retire_fd");                              // a recycled fd number must not serve stale filtered bytes (rax = fd)
    emitter.instruction("mov rdi, rax");                                        // descriptor whose mode is recorded
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // mode reported by stream_get_meta_data(): as passed, or the fixed rb / wb
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // its byte length
    emitter.instruction(&format!("call {record}"));                             // record it for this descriptor (rax = fd)
    emitter.instruction("jmp __rt_fopen_php_url_ret_x86");                      // return the duplicate
}
