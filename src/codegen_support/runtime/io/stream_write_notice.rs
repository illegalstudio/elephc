//! Purpose:
//! Emits `__rt_stream_write_notice`, which reports PHP's stream write failure notice:
//! `Notice: <fn>(): Write of <N> bytes failed with errno=<E> <strerror(E)>`, or `Send of`
//! when the descriptor is a socket, matching PHP's socket transport.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - The `fwrite`, `fprintf`, `vfprintf`, `fputcsv`, and `stream_copy_to_stream` lowerings
//!   after a negative write result.
//!
//! Key details:
//! - Inputs: the PHP function name (pointer, length) in x0/x1 (AArch64) or rdi/rsi (x86_64).
//! - errno, attempted byte count, and descriptor come from `_rt_stream_write_errno` /
//!   `_rt_stream_write_len` / `_rt_stream_write_fd`, published only by a failed raw `write`
//!   in `__rt_fwrite` (or a failed `__rt_fputcsv` record). A zero errno emits nothing: the
//!   silent paths are `EAGAIN`/`EINTR`, user-wrapper `stream_write()` results, phar write
//!   buffers, TLS sessions, and the zlib/bzip2/iconv write-filter helpers (which write and
//!   return on their own). The generic in-place filters still write through the raw path,
//!   so their failures do report.
//! - The socket check is `getsockopt(fd, SOL_SOCKET, SO_TYPE)`, run only on the failure path.
//! - The line is assembled from `__rt_diag_warning_fragment` pieces, so `@`, error handlers,
//!   and `error_reporting` apply exactly as for every other runtime notice.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

use super::fwrite::{WRITE_ERRNO_SYMBOL, WRITE_FD_SYMBOL, WRITE_LEN_SYMBOL};

/// `SO_TYPE` socket option, used only to ask whether the failed descriptor is a socket.
fn so_type(emitter: &Emitter) -> u32 {
    match emitter.platform {
        crate::codegen_support::platform::Platform::MacOS => 0x1008,
        _ => 3,
    }
}

/// Static text pieces of the notice, emitted as local literals after the routine.
const PIECES: [(&str, &str); 7] = [
    ("__rt_stream_write_notice_prefix", "Notice: "),
    ("__rt_stream_write_notice_parens", "(): "),
    ("__rt_stream_write_notice_write_of", "Write of "),
    ("__rt_stream_write_notice_send_of", "Send of "),
    ("__rt_stream_write_notice_failed", " bytes failed with errno="),
    ("__rt_stream_write_notice_space", " "),
    ("__rt_stream_write_notice_newline", "\n"),
];

/// Emits `__rt_stream_write_notice(name_ptr, name_len)`. No result; preserves nothing
/// beyond the C ABI callee-saved set.
pub fn emit_stream_write_notice(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_write_notice (PHP write-failure notice) ---");
    emitter.label_global("__rt_stream_write_notice");
    match emitter.target.arch {
        Arch::AArch64 => emit_aarch64(emitter),
        Arch::X86_64 => emit_x86_64(emitter),
    }
    for (label, text) in PIECES {
        emitter.label(label);
        emitter.instruction(&format!(".ascii {:?}", text));                     // static notice text piece
    }
}

/// Returns the byte length of one static notice piece.
fn piece_len(label: &str) -> usize {
    PIECES.iter().find(|(name, _)| *name == label).map(|(_, text)| text.len()).unwrap_or(0)
}

/// AArch64 body. Frame (96 bytes): [0..32) itoa window, [32] name ptr, [40] name len,
/// [48] errno, [56] strerror text, [64] SO_TYPE value, [68] its length, [80] saved x29/x30.
fn emit_aarch64(emitter: &mut Emitter) {
    emitter.instruction("sub sp, sp, #96");                                     // reserve the itoa window, saved inputs, and frame footer
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save the caller frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish this helper's frame pointer
    abi::emit_load_symbol_to_reg(emitter, "x10", WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("cbz x10, __rt_stream_write_notice_done");              // no raw-write errno recorded: nothing to report
    emitter.instruction("str x10, [sp, #48]");                                  // keep errno for the number and strerror text
    emitter.instruction("stp x0, x1, [sp, #32]");                               // keep the PHP function name

    // -- "Notice: <name>(): Write of " --
    emit_static_piece_aarch64(emitter, "__rt_stream_write_notice_prefix");
    emitter.instruction("ldp x1, x2, [sp, #32]");                               // fragment = the PHP function name
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the function name to the pending notice
    emit_static_piece_aarch64(emitter, "__rt_stream_write_notice_parens");

    // -- PHP's socket transport says "Send of"; plain descriptors say "Write of" --
    abi::emit_load_symbol_to_reg(emitter, "x0", WRITE_FD_SYMBOL, 0);
    emitter.instruction(&format!("mov x1, #{}", emitter.platform.sol_socket())); // level = SOL_SOCKET
    emitter.instruction(&format!("mov x2, #{}", so_type(emitter)));             // option = SO_TYPE, which only a socket answers
    emitter.instruction("add x3, sp, #64");                                     // option value buffer
    emitter.instruction("mov w9, #4");                                          // option buffer size = sizeof(int)
    emitter.instruction("str w9, [sp, #68]");                                   // socklen_t in/out length
    emitter.instruction("add x4, sp, #68");                                     // pointer to the option length
    emitter.bl_c("getsockopt");                                                 // w0 = 0 only for a socket descriptor
    emitter.instruction("cbnz w0, __rt_stream_write_notice_plain");             // not a socket: plain descriptor wording
    emit_static_piece_aarch64(emitter, "__rt_stream_write_notice_send_of");
    emitter.instruction("b __rt_stream_write_notice_count");                    // continue with the byte count
    emitter.label("__rt_stream_write_notice_plain");
    emit_static_piece_aarch64(emitter, "__rt_stream_write_notice_write_of");
    emitter.label("__rt_stream_write_notice_count");

    // -- "<N> bytes failed with errno=<E> " --
    abi::emit_load_symbol_to_reg(emitter, "x0", WRITE_LEN_SYMBOL, 0);
    emit_number_piece_aarch64(emitter);
    emit_static_piece_aarch64(emitter, "__rt_stream_write_notice_failed");
    emitter.instruction("ldr x0, [sp, #48]");                                   // reload errno for its decimal form
    emit_number_piece_aarch64(emitter);
    emit_static_piece_aarch64(emitter, "__rt_stream_write_notice_space");

    // -- strerror(errno) text, then the terminating newline completes the notice --
    emitter.instruction("ldr x0, [sp, #48]");                                   // strerror argument = errno
    emitter.bl_c("strerror");                                                   // x0 = the C library's message for errno
    emitter.instruction("str x0, [sp, #56]");                                   // keep the message pointer across strlen
    emitter.bl_c("strlen");                                                     // x0 = message byte length
    emitter.instruction("mov x2, x0");                                          // fragment length = message length
    emitter.instruction("ldr x1, [sp, #56]");                                   // fragment pointer = message text
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the errno description
    emitter.adrp("x1", "__rt_stream_write_notice_newline");
    emitter.add_lo12("x1", "x1", "__rt_stream_write_notice_newline");
    emitter.instruction("mov x2, #1");                                          // the newline is one byte
    emitter.instruction("bl __rt_diag_warning");                                // finish and dispatch the complete notice

    emitter.label("__rt_stream_write_notice_done");
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore the caller frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release this helper's frame
    emitter.instruction("ret");                                                 // return to the write builtin
}

/// Appends one static notice piece as a warning fragment (AArch64).
fn emit_static_piece_aarch64(emitter: &mut Emitter, label: &str) {
    emitter.adrp("x1", label);
    emitter.add_lo12("x1", "x1", label);
    emitter.instruction(&format!("mov x2, #{}", piece_len(label)));             // fragment length of the static piece
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the static piece to the pending notice
}

/// Formats x0 as decimal in the frame's itoa window and appends it as a fragment (AArch64).
fn emit_number_piece_aarch64(emitter: &mut Emitter) {
    emitter.instruction("mov x1, sp");                                          // destination = the 21-byte itoa window at the frame base
    emitter.instruction("bl __rt_itoa_into");                                   // x0 = digits pointer, x1 = digit count
    emitter.instruction("mov x2, x1");                                          // fragment length = digit count
    emitter.instruction("mov x1, x0");                                          // fragment pointer = first digit
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the number to the pending notice
}

/// x86_64 body. Frame: [rbp-80..rbp-48) itoa window, [rbp-48] SO_TYPE value, [rbp-44] its
/// length, [rbp-8] name ptr, [rbp-16] name len, [rbp-24] errno, [rbp-32] strerror text.
fn emit_x86_64(emitter: &mut Emitter) {
    emitter.instruction("push rbp");                                            // save the caller frame pointer and realign rsp
    emitter.instruction("mov rbp, rsp");                                        // establish this helper's frame pointer
    emitter.instruction("sub rsp, 80");                                         // reserve the itoa window, saved inputs, and SO_TYPE buffer, keeping 16-byte alignment
    abi::emit_load_symbol_to_reg(emitter, "r10", WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("test r10, r10");                                       // was a raw-write errno recorded?
    emitter.instruction("jz __rt_stream_write_notice_done");                    // no: nothing to report
    emitter.instruction("mov QWORD PTR [rbp - 24], r10");                       // keep errno for the number and strerror text
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the PHP function name pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // keep the PHP function name length

    // -- "Notice: <name>(): Write of " --
    emit_static_piece_x86_64(emitter, "__rt_stream_write_notice_prefix");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fragment pointer = the PHP function name
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // fragment length = the name length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the function name to the pending notice
    emit_static_piece_x86_64(emitter, "__rt_stream_write_notice_parens");

    // -- PHP's socket transport says "Send of"; plain descriptors say "Write of" --
    abi::emit_load_symbol_to_reg(emitter, "rdi", WRITE_FD_SYMBOL, 0);
    emitter.instruction(&format!("mov esi, {}", emitter.platform.sol_socket())); // level = SOL_SOCKET
    emitter.instruction(&format!("mov edx, {}", so_type(emitter)));             // option = SO_TYPE, which only a socket answers
    emitter.instruction("lea rcx, [rbp - 48]");                                 // option value buffer
    emitter.instruction("mov DWORD PTR [rbp - 44], 4");                         // socklen_t in/out length = sizeof(int)
    emitter.instruction("lea r8, [rbp - 44]");                                  // pointer to the option length
    emitter.bl_c("getsockopt");                                                 // eax = 0 only for a socket descriptor
    emitter.instruction("test eax, eax");                                       // did the descriptor answer SO_TYPE?
    emitter.instruction("jnz __rt_stream_write_notice_plain");                  // not a socket: plain descriptor wording
    emit_static_piece_x86_64(emitter, "__rt_stream_write_notice_send_of");
    emitter.instruction("jmp __rt_stream_write_notice_count");                  // continue with the byte count
    emitter.label("__rt_stream_write_notice_plain");
    emit_static_piece_x86_64(emitter, "__rt_stream_write_notice_write_of");
    emitter.label("__rt_stream_write_notice_count");

    // -- "<N> bytes failed with errno=<E> " --
    abi::emit_load_symbol_to_reg(emitter, "rdi", WRITE_LEN_SYMBOL, 0);
    emit_number_piece_x86_64(emitter);
    emit_static_piece_x86_64(emitter, "__rt_stream_write_notice_failed");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // reload errno for its decimal form
    emit_number_piece_x86_64(emitter);
    emit_static_piece_x86_64(emitter, "__rt_stream_write_notice_space");

    // -- strerror(errno) text, then the terminating newline completes the notice --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // strerror argument = errno
    emitter.bl_c("strerror");                                                   // rax = the C library's message for errno
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the message pointer across strlen
    emitter.instruction("mov rdi, rax");                                        // strlen argument = the message
    emitter.bl_c("strlen");                                                     // rax = message byte length
    emitter.instruction("mov rsi, rax");                                        // fragment length = message length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 32]");                       // fragment pointer = message text
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the errno description
    emitter.instruction("lea rdi, [rip + __rt_stream_write_notice_newline]");   // fragment pointer = the terminating newline
    emitter.instruction("mov esi, 1");                                          // the newline is one byte
    emitter.instruction("call __rt_diag_warning");                              // finish and dispatch the complete notice

    emitter.label("__rt_stream_write_notice_done");
    emitter.instruction("mov rsp, rbp");                                        // release this helper's frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the write builtin
}

/// Appends one static notice piece as a warning fragment (x86_64).
fn emit_static_piece_x86_64(emitter: &mut Emitter, label: &str) {
    emitter.instruction(&format!("lea rdi, [rip + {}]", label));                // fragment pointer = the static piece
    emitter.instruction(&format!("mov esi, {}", piece_len(label)));             // fragment length of the static piece
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the static piece to the pending notice
}

/// Formats rdi as decimal in the frame's itoa window and appends it as a fragment (x86_64).
fn emit_number_piece_x86_64(emitter: &mut Emitter) {
    emitter.instruction("lea rsi, [rbp - 80]");                                 // destination = the 21-byte itoa window at the frame base
    emitter.instruction("call __rt_itoa_into");                                 // rax = digits pointer, rdx = digit count
    emitter.instruction("mov rdi, rax");                                        // fragment pointer = first digit
    emitter.instruction("mov rsi, rdx");                                        // fragment length = digit count
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the number to the pending notice
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Every supported target emits the notice helper, reads the recorded errno, and
    /// reaches libc `strerror` through the platform C-symbol spelling.
    #[test]
    fn test_stream_write_notice_emits_for_every_supported_target() {
        for (target, strerror) in [
            (Target::new(Platform::MacOS, Arch::AArch64), "bl _strerror"),
            (Target::new(Platform::Linux, Arch::AArch64), "bl strerror"),
            (Target::new(Platform::Linux, Arch::X86_64), "call strerror"),
        ] {
            let mut emitter = Emitter::new(target);
            emit_stream_write_notice(&mut emitter);
            let asm = emitter.output();
            assert!(asm.contains("__rt_stream_write_notice:"), "{target:?}: {asm}");
            assert!(asm.contains(WRITE_ERRNO_SYMBOL), "{target:?}: {asm}");
            assert!(asm.contains(WRITE_LEN_SYMBOL), "{target:?}: {asm}");
            assert!(asm.contains(strerror), "{target:?}: {asm}");
            assert!(asm.contains("\" bytes failed with errno=\""), "{target:?}: {asm}");
        }
    }
}
