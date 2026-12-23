//! Purpose:
//! Emits the inner sources of the run-time stream layer that are not files or network URLs:
//! `__rt_stream_data_url` decodes a `data:` URL (RFC 2397) and `__rt_stream_php_inner` reads a
//! `php://` stream, so `compress.zlib://`, `compress.bzip2://` and `php://filter` can wrap them.
//!
//! Called from:
//! - `__rt_stream_inner_read` (`crate::codegen_support::runtime::io::stream_url_contents`).
//! - `crate::codegen_support::runtime::emitters` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - `data:` follows php-src's `php_stream_url_wrap_rfc2397`: php finds the wrapper without
//!   regard to case but then requires the exact bytes `data:` (so `DATA:` fails quietly), an
//!   optional `//` follows, the payload starts after the first `,`, and the media
//!   part must be empty, a type with a `/`, or `;base64` alone; parameters are `;name=value`
//!   and `;base64` may only close them. A base64 payload decodes in php's strict mode through
//!   `__rt_base64_decode`, any other payload through `__rt_urldecode` (php_url_decode).
//! - Both routines fail quietly with a null pointer, as php's inner opens do; the wrapper
//!   that called them reports "Failed to open stream: operation failed". The one exception is
//!   an unknown `php://` name, which php reports as "Invalid php:// URL specified" under the
//!   calling function's name.
//! - `php://stdin`, `php://stdout`, `php://stderr` and `php://fd/N` open through
//!   `__rt_fopen_php_url` with `_stream_open_quiet` set, so its `fd/N` warnings stay silent;
//!   the duplicate is read to its end, closed, and its fd table entries reset. `php://input`
//!   reads `__rt_php_input` (the request body under `--web`, empty otherwise) and
//!   `php://output` reads empty, like php's CLI.
//! - An open-only descriptor or plain file stays open: the `_stream_opened` marker carries it as
//!   `fd + 1` in the length register. `__rt_stream_opened_take` reads it (php reads the stream
//!   it opened, never the path again) and `__rt_stream_opened_release` closes it; both clear
//!   the descriptor's fd-table state the way `__rt_fopen` and the php:// reader do.
//! - Results are owned strings: `__rt_stream_inner_own` persists the decoder's or reader's
//!   result and releases its source when persist copied it, since a result that outgrew the
//!   concat scratch is a heap block of its own that nothing else would free.

use super::stream_url_contents::{
    emit_ci_prefix_test, emit_diag, DiagPart, FLAG_KEEP_OPEN, FLAG_MUST_SEEK, FLAG_OPEN_ONLY,
};
use crate::codegen_support::fd_tables::{self, FdTable};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// `php://` stream names read through `__rt_fopen_php_url`, matched exactly.
const DESCRIPTOR_NAMES: [&str; 3] = ["stdin", "stdout", "stderr"];

/// Emits both inner-source routines for the active target.
pub fn emit_stream_inner_sources(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_data_url_x86_64(emitter);
        emit_php_inner_x86_64(emitter);
        emit_inner_own_x86_64(emitter);
    } else {
        emit_data_url_aarch64(emitter);
        emit_php_inner_aarch64(emitter);
        emit_inner_own_aarch64(emitter);
    }
    emit_file_opens(emitter);
    emit_opened_take(emitter);
    emit_opened_release(emitter);
}

/// Emits the stores that clear a descriptor's EOF, php:// wrapper and origin state, as
/// `__rt_fopen` does for a new descriptor. The descriptor is in `fd` (kept).
pub(super) fn emit_fd_state_reset(emitter: &mut Emitter, fd: &str) {
    let (a, b) = if emitter.target.arch == Arch::AArch64 { ("x9", "x10") } else { ("r9", "r10") };
    for table in [FdTable::EofFlags, FdTable::PhpWrapperFds, FdTable::StreamOrigin] {
        fd_tables::emit_clear_fd_byte(emitter, table, fd, a, b);
    }
}

/// Emits `__rt_stream_opened_take`: turns an open-only result into the stream's bytes.
///
/// Input: AArch64 `x1`/`x2` (x86_64 `rax`/`rdx`) = what an open returned. Bytes come back as
/// they are; the `_stream_opened` marker with `fd + 1` is read to its end from that descriptor,
/// which is then closed and cleared, and the marker without a descriptor gives a null pointer.
fn emit_opened_take(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_opened_take ---");
    emitter.label_global("__rt_stream_opened_take");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("stp x29, x30, [sp, #-48]!");                       // save frame pointer and return address
        emitter.instruction("mov x29, sp");                                     // establish the frame pointer
        elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "x9");
        emitter.instruction("cmp x1, x9");                                      // only the open marker?
        emitter.instruction("b.ne __rt_sot_return");                            // no: these are the bytes
        emitter.instruction("cbz x2, __rt_sot_none");                           // a marker without a descriptor reads nothing
        elephc_memoir::buffers::stream_opened::emit_decode_fd(emitter, "x2", "x0");                                  // the open descriptor
        emitter.instruction("str x0, [sp, #16]");                               // keep it across the read
        emitter.instruction("bl __rt_stream_get_contents");                     // x1/x2 = every remaining byte
        emitter.instruction("stp x1, x2, [sp, #24]");                           // keep them across the close
        emitter.instruction("ldr x0, [sp, #16]");                               // the descriptor
        elephc_memoir::buffers::native_fd_owner::emit_close_transferred_fd(emitter);                                                  // release it
        emitter.instruction("ldr x0, [sp, #16]");                               // the closed descriptor number
        emit_fd_state_reset(emitter, "x0");
        emitter.instruction("ldp x1, x2, [sp, #24]");                           // the bytes read
        emitter.instruction("bl __rt_stream_inner_own");                        // x1/x2 = owned bytes
        emitter.instruction("b __rt_sot_return");                               // return them
        emitter.label("__rt_sot_none");
        emitter.instruction("mov x1, #0");                                      // null pointer = nothing to read
        emitter.instruction("mov x2, #0");                                      // zero length
        emitter.label("__rt_sot_return");
        emitter.instruction("ldp x29, x30, [sp], #48");                         // restore frame pointer and return address
    } else {
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the frame pointer
        emitter.instruction("sub rsp, 32");                                     // three slots, keeping the stack 16-byte aligned
        elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "r9");
        emitter.instruction("cmp rax, r9");                                     // only the open marker?
        emitter.instruction("jne __rt_sot_return_x86");                         // no: these are the bytes
        emitter.instruction("test rdx, rdx");                                   // does it carry a descriptor?
        emitter.instruction("jz __rt_sot_none_x86");                            // no: nothing to read
        elephc_memoir::buffers::stream_opened::emit_decode_fd(emitter, "rdx", "rdi");                              // the open descriptor
        emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                    // keep it across the read
        emitter.instruction("call __rt_stream_get_contents");                   // rax/rdx = every remaining byte
        emitter.instruction("mov QWORD PTR [rbp - 16], rax");                   // keep them across the close
        emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                   // and their length
        emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                    // the descriptor
        elephc_memoir::buffers::native_fd_owner::emit_close_transferred_fd(emitter);                                                  // release it
        emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                    // the closed descriptor number
        emit_fd_state_reset(emitter, "rax");
        emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                   // the bytes read
        emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                   // their length
        emitter.instruction("call __rt_stream_inner_own");                      // rax/rdx = owned bytes
        emitter.instruction("jmp __rt_sot_return_x86");                         // return them
        emitter.label("__rt_sot_none_x86");
        emitter.instruction("xor eax, eax");                                    // null pointer = nothing to read
        emitter.instruction("xor edx, edx");                                    // zero length
        emitter.label("__rt_sot_return_x86");
        emitter.instruction("leave");                                           // release the frame and restore the caller frame pointer
    }
    emitter.instruction("ret");                                                 // return the bytes
}

/// Emits `__rt_stream_opened_release`: releases whatever an open returned. The marker's
/// descriptor is closed and cleared, a string is freed (`__rt_heap_free_safe` skips scratch and
/// the static marker). Input: AArch64 `x1`/`x2`, x86_64 `rax`/`rdx`.
fn emit_opened_release(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_opened_release ---");
    emitter.label_global("__rt_stream_opened_release");
    if emitter.target.arch == Arch::AArch64 {
        emitter.instruction("stp x29, x30, [sp, #-32]!");                       // save frame pointer and return address
        emitter.instruction("mov x29, sp");                                     // establish the frame pointer
        elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "x9");
        emitter.instruction("cmp x1, x9");                                      // the open marker?
        emitter.instruction("b.ne __rt_sor_free");                              // no: a string
        emitter.instruction("cbz x2, __rt_sor_done");                           // no descriptor to close
        elephc_memoir::buffers::stream_opened::emit_decode_fd(emitter, "x2", "x0");                                  // the open descriptor
        emitter.instruction("str x0, [sp, #16]");                               // keep it across the close
        elephc_memoir::buffers::native_fd_owner::emit_close_transferred_fd(emitter);                                                  // release it unread
        emitter.instruction("ldr x0, [sp, #16]");                               // the closed descriptor number
        emit_fd_state_reset(emitter, "x0");
        emitter.instruction("b __rt_sor_done");                                 // done
        emitter.label("__rt_sor_free");
        emitter.instruction("mov x0, x1");                                      // the string
        elephc_memoir::buffers::owned_bytes::emit_release_safe(emitter, "x0");                          // release it
        emitter.label("__rt_sor_done");
        emitter.instruction("ldp x29, x30, [sp], #32");                         // restore frame pointer and return address
    } else {
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer
        emitter.instruction("mov rbp, rsp");                                    // establish the frame pointer
        emitter.instruction("sub rsp, 16");                                     // one slot, keeping the stack 16-byte aligned
        elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "r9");
        emitter.instruction("cmp rax, r9");                                     // the open marker?
        emitter.instruction("jne __rt_sor_free_x86");                           // no: a string
        emitter.instruction("test rdx, rdx");                                   // does it carry a descriptor?
        emitter.instruction("jz __rt_sor_done_x86");                            // no: nothing to close
        elephc_memoir::buffers::stream_opened::emit_decode_fd(emitter, "rdx", "rdi");                              // the open descriptor
        emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                    // keep it across the close
        elephc_memoir::buffers::native_fd_owner::emit_close_transferred_fd(emitter);                                                  // release it unread
        emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                    // the closed descriptor number
        emit_fd_state_reset(emitter, "rax");
        emitter.instruction("jmp __rt_sor_done_x86");                           // done
        emitter.label("__rt_sor_free_x86");
        elephc_memoir::buffers::owned_bytes::emit_release_safe(emitter, "rax");                        // release the string
        emitter.label("__rt_sor_done_x86");
        emitter.instruction("leave");                                           // release the frame and restore the caller frame pointer
    }
    emitter.instruction("ret");                                                 // done
}

/// Emits `__rt_stream_file_opens`: opens a plain file read-only for an open-only inner stream
/// (php opens a directory too, and reads nothing before the cast) and keeps it open.
///
/// Input: AArch64 `x1`/`x2` (x86_64 `rax`/`rdx`) = path. Output: the same registers = the
/// `_stream_opened` marker with `fd + 1`, or a null pointer when the open fails.
fn emit_file_opens(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_file_opens ---");
    emitter.label_global("__rt_stream_file_opens");
    if emitter.target.arch == Arch::AArch64 {
        let plat = emitter.platform;
        emitter.instruction("stp x29, x30, [sp, #-16]!");                       // save frame pointer and return address
        emitter.instruction("mov x29, sp");                                     // establish the frame pointer
        emitter.instruction("bl __rt_cstr");                                    // x0 = null-terminated path
        emitter.instruction("mov x1, #0");                                      // O_RDONLY
        emitter.instruction("mov x2, #0");                                      // no mode for a read-only open
        emitter.syscall(5);
        if plat.needs_cmp_before_error_branch() {
            emitter.instruction("cmp x0, #0");                                  // compare the Linux open result against the success sentinel
        }
        emitter.instruction(&plat.branch_on_syscall_success("__rt_sfo_opened")); // the file opened
        emitter.instruction("mov x1, #0");                                      // null pointer = open failure
        emitter.instruction("mov x2, #0");                                      // zero failure length
        emitter.instruction("b __rt_sfo_return");                               // return it
        emitter.label("__rt_sfo_opened");
        emit_fd_state_reset(emitter, "x0");
        elephc_memoir::buffers::stream_opened::emit_encode_fd(emitter, "x0", "x2");                                  // the marker carries the descriptor
        elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "x1");
        emitter.label("__rt_sfo_return");
        emitter.instruction("ldp x29, x30, [sp], #16");                         // restore frame pointer and return address
    } else {
        emitter.instruction("push rbp");                                        // preserve the caller frame pointer and align the calls
        emitter.instruction("mov rbp, rsp");                                    // establish the frame pointer
        emitter.instruction("call __rt_cstr");                                  // rax = null-terminated path
        emitter.instruction("mov rdi, rax");                                    // the path to open
        emitter.instruction("xor esi, esi");                                    // O_RDONLY
        emitter.instruction("call open");                                       // open it through libc
        emitter.instruction("cmp eax, 0");                                      // a negative C int is a failure
        emitter.instruction("jl __rt_sfo_fail_x86");                            // the file did not open
        emitter.instruction("cdqe");                                            // the descriptor as a 64-bit value
        emit_fd_state_reset(emitter, "rax");
        elephc_memoir::buffers::stream_opened::emit_encode_fd(emitter, "rax", "rdx");                              // the marker carries the descriptor
        elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "rax");
        emitter.instruction("jmp __rt_sfo_return_x86");                         // return the open marker
        emitter.label("__rt_sfo_fail_x86");
        emitter.instruction("xor eax, eax");                                    // null pointer = open failure
        emitter.instruction("xor edx, edx");                                    // zero failure length
        emitter.label("__rt_sfo_return_x86");
        emitter.instruction("pop rbp");                                         // restore the caller frame pointer
    }
    emitter.instruction("ret");                                                 // return the open result
}

/// Emits the AArch64 `__rt_stream_inner_own`: `x1`/`x2` = a transient result (concat scratch, a
/// concat temporary, or a heap block from `__rt_concat_reserve`); returns `x1`/`x2` = an owned
/// string. When `__rt_str_persist` copied instead of adopting, the source is released
/// (`__rt_heap_free_safe` skips scratch).
fn emit_inner_own_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_inner_own ---");
    emitter.label_global("__rt_stream_inner_own");
    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the frame pointer
    emitter.instruction("str x1, [sp, #16]");                                   // remember the transient source
    elephc_memoir::strings::str_persist::emit_persist_prepared(emitter);                                 // x1/x2 = owned copy, or the source adopted in place
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload the source
    emitter.instruction("cmp x0, x1");                                          // was the source adopted?
    emitter.instruction("b.eq __rt_sio_done");                                  // yes: it is the result now
    emitter.instruction("stp x1, x2, [sp, #16]");                               // keep the owned copy across the release
    elephc_memoir::buffers::owned_bytes::emit_release_safe(emitter, "x0");                              // release a heap-backed source; scratch is skipped
    emitter.instruction("ldp x1, x2, [sp, #16]");                               // reload the owned copy
    emitter.label("__rt_sio_done");
    emitter.instruction("ldp x29, x30, [sp], #32");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // return the owned string
}

/// Emits the x86_64 `__rt_stream_inner_own`: `rax`/`rdx` in and out, as on AArch64.
fn emit_inner_own_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_inner_own ---");
    emitter.label_global("__rt_stream_inner_own");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 16");                                         // two slots, keeping the stack 16-byte aligned
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // remember the transient source
    elephc_memoir::strings::str_persist::emit_persist_prepared(emitter);                               // rax/rdx = owned copy, or the source adopted in place
    emitter.instruction("cmp rax, QWORD PTR [rbp - 8]");                        // was the source adopted?
    emitter.instruction("je __rt_sio_done_x86");                                // yes: it is the result now
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the owned length across the release
    emitter.instruction("xchg rax, QWORD PTR [rbp - 8]");                       // keep the owned copy, load the source
    elephc_memoir::buffers::owned_bytes::emit_release_safe(emitter, "rax");                            // release a heap-backed source; scratch is skipped
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // reload the owned copy
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // reload its length
    emitter.label("__rt_sio_done_x86");
    emitter.instruction("leave");                                               // release the frame and restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the owned string
}

/// Emits the AArch64 `__rt_stream_data_url`: `x1`/`x2` = a URL that starts with `data:` in any
/// case; returns `x1`/`x2` = the owned payload, or `x1` = 0 when php refuses the URL.
fn emit_data_url_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_data_url ---");
    emitter.label_global("__rt_stream_data_url");
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the frame pointer
    for (index, byte) in b"data:".iter().enumerate() {
        emitter.instruction(&format!("ldrb w9, [x1, #{index}]"));               // next scheme byte
        emitter.instruction(&format!("cmp w9, #{byte}"));                       // php compares "data:" with memcmp
        emitter.instruction("b.ne __rt_sdu_fail");                              // another spelling does not open
    }
    emitter.instruction("add x1, x1, #5");                                      // skip "data:"
    emitter.instruction("sub x2, x2, #5");                                      // bytes after the scheme
    emitter.instruction("cmp x2, #2");                                          // room for a "//"?
    emitter.instruction("b.lo __rt_sdu_find_comma");                            // no: the media part starts here
    emitter.instruction("ldrb w9, [x1]");                                       // first byte after the scheme
    emitter.instruction("cmp w9, #0x2f");                                       // '/'?
    emitter.instruction("b.ne __rt_sdu_find_comma");                            // no "//" to skip
    emitter.instruction("ldrb w9, [x1, #1]");                                   // second byte after the scheme
    emitter.instruction("cmp w9, #0x2f");                                       // '/'?
    emitter.instruction("b.ne __rt_sdu_find_comma");                            // no "//" to skip
    emitter.instruction("add x1, x1, #2");                                      // skip the "//"
    emitter.instruction("sub x2, x2, #2");                                      // bytes after it

    // -- x3 = index of the first ',' (the media part's length) --
    emitter.label("__rt_sdu_find_comma");
    emitter.instruction("mov x3, #0");                                          // scan index
    emitter.label("__rt_sdu_comma_loop");
    emitter.instruction("cmp x3, x2");                                          // scanned everything?
    emitter.instruction("b.hs __rt_sdu_fail");                                  // php: no comma in URL
    emitter.instruction("ldrb w9, [x1, x3]");                                   // next byte
    emitter.instruction("cmp w9, #0x2c");                                       // ','?
    emitter.instruction("b.eq __rt_sdu_comma");                                 // found the payload separator
    emitter.instruction("add x3, x3, #1");                                      // advance the scan index
    emitter.instruction("b __rt_sdu_comma_loop");                               // keep scanning
    emitter.label("__rt_sdu_comma");
    emitter.instruction("mov x13, #0");                                         // not base64 until ";base64" closes the media part
    emitter.instruction("cbz x3, __rt_sdu_decode");                             // an empty media part is valid

    // -- x4 = first ';', x5 = first '/' in the media part (-1 when absent) --
    emitter.instruction("mov x4, #-1");                                         // no ';' yet
    emitter.instruction("mov x5, #-1");                                         // no '/' yet
    emitter.instruction("mov x9, #0");                                          // media scan index
    emitter.label("__rt_sdu_meta_loop");
    emitter.instruction("cmp x9, x3");                                          // scanned the media part?
    emitter.instruction("b.hs __rt_sdu_meta_done");                             // classify it
    emitter.instruction("ldrb w10, [x1, x9]");                                  // media byte
    emitter.instruction("cmp w10, #0x3b");                                      // ';'?
    emitter.instruction("b.ne __rt_sdu_meta_slash");                            // no: check for '/'
    emitter.instruction("tbz x4, #63, __rt_sdu_meta_slash");                    // keep the first ';' only
    emitter.instruction("mov x4, x9");                                          // first ';'
    emitter.label("__rt_sdu_meta_slash");
    emitter.instruction("cmp w10, #0x2f");                                      // '/'?
    emitter.instruction("b.ne __rt_sdu_meta_next");                             // no: next byte
    emitter.instruction("tbz x5, #63, __rt_sdu_meta_next");                     // keep the first '/' only
    emitter.instruction("mov x5, x9");                                          // first '/'
    emitter.label("__rt_sdu_meta_next");
    emitter.instruction("add x9, x9, #1");                                      // advance the media scan index
    emitter.instruction("b __rt_sdu_meta_loop");                                // keep scanning
    emitter.label("__rt_sdu_meta_done");
    emitter.instruction("tbz x4, #63, __rt_sdu_has_semi");                      // parameters follow
    emitter.instruction("tbnz x5, #63, __rt_sdu_fail");                         // php: illegal media type (no '/' and no ';')
    emitter.instruction("b __rt_sdu_decode");                                   // a bare media type
    emitter.label("__rt_sdu_has_semi");
    emitter.instruction("tbnz x5, #63, __rt_sdu_lead_semi");                    // no media type before the ';'
    emitter.instruction("cmp x5, x4");                                          // does the type's '/' come first?
    emitter.instruction("b.hs __rt_sdu_lead_semi");                             // no media type before the ';'
    emitter.instruction("mov x9, x4");                                          // parameters start at the first ';'
    emitter.instruction("b __rt_sdu_param");                                    // read them
    emitter.label("__rt_sdu_lead_semi");
    emitter.instruction("cbnz x4, __rt_sdu_fail");                              // php: illegal media type
    emitter.instruction("cmp x3, #7");                                          // exactly ";base64"?
    emitter.instruction("b.ne __rt_sdu_fail");                                  // php: illegal media type
    emitter.instruction("add x10, x1, #1");                                     // the bytes after the ';'
    emit_base64_word_test_aarch64(emitter, "x10");
    emitter.instruction("mov x13, #1");                                         // the payload is base64
    emitter.instruction("b __rt_sdu_decode");                                   // decode it

    // -- parameters: x9 sits on a ';' --
    emitter.label("__rt_sdu_param");
    emitter.instruction("cmp x9, x3");                                          // any parameter left?
    emitter.instruction("b.hs __rt_sdu_decode");                                // no: decode the payload
    emitter.instruction("add x9, x9, #1");                                      // skip the ';'
    emitter.instruction("mov x6, #-1");                                         // no '=' yet
    emitter.instruction("mov x7, #-1");                                         // no ';' yet
    emitter.instruction("mov x10, x9");                                         // parameter scan index
    emitter.label("__rt_sdu_param_scan");
    emitter.instruction("cmp x10, x3");                                         // scanned the media part?
    emitter.instruction("b.hs __rt_sdu_param_scanned");                         // classify the parameter
    emitter.instruction("ldrb w11, [x1, x10]");                                 // parameter byte
    emitter.instruction("cmp w11, #0x3d");                                      // '='?
    emitter.instruction("b.ne __rt_sdu_param_semi");                            // no: check for ';'
    emitter.instruction("tbz x6, #63, __rt_sdu_param_semi");                    // keep the first '=' only
    emitter.instruction("mov x6, x10");                                         // first '='
    emitter.label("__rt_sdu_param_semi");
    emitter.instruction("cmp w11, #0x3b");                                      // ';'?
    emitter.instruction("b.ne __rt_sdu_param_next");                            // no: next byte
    emitter.instruction("tbz x7, #63, __rt_sdu_param_next");                    // keep the first ';' only
    emitter.instruction("mov x7, x10");                                         // first ';'
    emitter.label("__rt_sdu_param_next");
    emitter.instruction("add x10, x10, #1");                                    // advance the parameter scan index
    emitter.instruction("b __rt_sdu_param_scan");                               // keep scanning
    emitter.label("__rt_sdu_param_scanned");
    emitter.instruction("tbnz x6, #63, __rt_sdu_base64");                       // no '=': only ";base64" may close the media part
    emitter.instruction("tbnz x7, #63, __rt_sdu_decode");                       // the last parameter runs to the ','
    emitter.instruction("cmp x7, x6");                                          // does a ';' come before the '='?
    emitter.instruction("b.lo __rt_sdu_base64");                                // yes: only ";base64" may stand here
    emitter.instruction("mov x9, x7");                                          // the next parameter starts at that ';'
    emitter.instruction("b __rt_sdu_param");                                    // read it
    emitter.label("__rt_sdu_base64");
    emitter.instruction("sub x10, x3, x9");                                     // bytes left in the media part
    emitter.instruction("cmp x10, #6");                                         // exactly "base64"?
    emitter.instruction("b.ne __rt_sdu_fail");                                  // php: illegal parameter
    emitter.instruction("add x10, x1, x9");                                     // the remaining bytes
    emit_base64_word_test_aarch64(emitter, "x10");
    emitter.instruction("mov x13, #1");                                         // the payload is base64

    // -- decode the payload after the ',' --
    emitter.label("__rt_sdu_decode");
    emitter.instruction("add x1, x1, x3");                                      // the ','
    emitter.instruction("add x1, x1, #1");                                      // payload start
    emitter.instruction("sub x2, x2, x3");                                      // bytes from the ','
    emitter.instruction("sub x2, x2, #1");                                      // payload length
    emitter.instruction("cbz x13, __rt_sdu_url");                               // a plain payload is url-decoded
    emitter.instruction("mov x3, #1");                                          // php decodes data: base64 strictly
    emitter.instruction("bl __rt_base64_decode");                               // x0 = 1 and x1/x2 = bytes on success
    emitter.instruction("cbz x0, __rt_sdu_fail");                               // php: unable to decode
    emitter.instruction("b __rt_sdu_persist");                                  // own the bytes
    emitter.label("__rt_sdu_url");
    emitter.instruction("bl __rt_urldecode");                                   // x1/x2 = url-decoded payload
    emitter.label("__rt_sdu_persist");
    emitter.instruction("bl __rt_stream_inner_own");                            // x1/x2 = owned payload
    emitter.instruction("b __rt_sdu_return");                                   // return it
    emitter.label("__rt_sdu_fail");
    emitter.instruction("mov x1, #0");                                          // null pointer: php refuses the URL
    emitter.instruction("mov x2, #0");                                          // zero failure length
    emitter.label("__rt_sdu_return");
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore frame pointer and return address
    emitter.instruction("ret");                                                 // return the payload or null
}

/// Emits the AArch64 test that the six bytes at `ptr` spell `base64` exactly (php compares
/// with memcmp), branching to `__rt_sdu_fail` otherwise. Clobbers `w11`.
fn emit_base64_word_test_aarch64(emitter: &mut Emitter, ptr: &str) {
    for (index, byte) in b"base64".iter().enumerate() {
        emitter.instruction(&format!("ldrb w11, [{ptr}, #{index}]"));           // next byte of the parameter
        emitter.instruction(&format!("cmp w11, #{byte}"));                      // does it match "base64"?
        emitter.instruction("b.ne __rt_sdu_fail");                              // php: illegal parameter
    }
}

/// Emits the x86_64 `__rt_stream_data_url`: `rax`/`rdx` = a URL that starts with `data:` in
/// any case; returns `rax`/`rdx` = the owned payload, or `rax` = 0 when php refuses the URL.
fn emit_data_url_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_data_url ---");
    emitter.label_global("__rt_stream_data_url");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer and align calls
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    for (index, byte) in b"data:".iter().enumerate() {
        emitter.instruction(&format!("cmp BYTE PTR [rax + {index}], {byte}"));  // php compares "data:" with memcmp
        emitter.instruction("jne __rt_sdu_fail_x86");                           // another spelling does not open
    }
    emitter.instruction("add rax, 5");                                          // skip "data:"
    emitter.instruction("sub rdx, 5");                                          // bytes after the scheme
    emitter.instruction("cmp rdx, 2");                                          // room for a "//"?
    emitter.instruction("jb __rt_sdu_find_comma_x86");                          // no: the media part starts here
    emitter.instruction("cmp BYTE PTR [rax], 0x2f");                            // '/'?
    emitter.instruction("jne __rt_sdu_find_comma_x86");                         // no "//" to skip
    emitter.instruction("cmp BYTE PTR [rax + 1], 0x2f");                        // '/'?
    emitter.instruction("jne __rt_sdu_find_comma_x86");                         // no "//" to skip
    emitter.instruction("add rax, 2");                                          // skip the "//"
    emitter.instruction("sub rdx, 2");                                          // bytes after it

    // -- rcx = index of the first ',' (the media part's length) --
    emitter.label("__rt_sdu_find_comma_x86");
    emitter.instruction("xor ecx, ecx");                                        // scan index
    emitter.label("__rt_sdu_comma_loop_x86");
    emitter.instruction("cmp rcx, rdx");                                        // scanned everything?
    emitter.instruction("jae __rt_sdu_fail_x86");                               // php: no comma in URL
    emitter.instruction("cmp BYTE PTR [rax + rcx], 0x2c");                      // ','?
    emitter.instruction("je __rt_sdu_comma_x86");                               // found the payload separator
    emitter.instruction("inc rcx");                                             // advance the scan index
    emitter.instruction("jmp __rt_sdu_comma_loop_x86");                         // keep scanning
    emitter.label("__rt_sdu_comma_x86");
    emitter.instruction("xor esi, esi");                                        // not base64 until ";base64" closes the media part
    emitter.instruction("test rcx, rcx");                                       // an empty media part?
    emitter.instruction("jz __rt_sdu_decode_x86");                              // is valid

    // -- r8 = first ';', r9 = first '/' in the media part (-1 when absent) --
    emitter.instruction("mov r8, -1");                                          // no ';' yet
    emitter.instruction("mov r9, -1");                                          // no '/' yet
    emitter.instruction("xor r10d, r10d");                                      // media scan index
    emitter.label("__rt_sdu_meta_loop_x86");
    emitter.instruction("cmp r10, rcx");                                        // scanned the media part?
    emitter.instruction("jae __rt_sdu_meta_done_x86");                          // classify it
    emitter.instruction("movzx r11d, BYTE PTR [rax + r10]");                    // media byte
    emitter.instruction("cmp r11d, 0x3b");                                      // ';'?
    emitter.instruction("jne __rt_sdu_meta_slash_x86");                         // no: check for '/'
    emitter.instruction("test r8, r8");                                         // already seen a ';'?
    emitter.instruction("jns __rt_sdu_meta_slash_x86");                         // keep the first ';' only
    emitter.instruction("mov r8, r10");                                         // first ';'
    emitter.label("__rt_sdu_meta_slash_x86");
    emitter.instruction("cmp r11d, 0x2f");                                      // '/'?
    emitter.instruction("jne __rt_sdu_meta_next_x86");                          // no: next byte
    emitter.instruction("test r9, r9");                                         // already seen a '/'?
    emitter.instruction("jns __rt_sdu_meta_next_x86");                          // keep the first '/' only
    emitter.instruction("mov r9, r10");                                         // first '/'
    emitter.label("__rt_sdu_meta_next_x86");
    emitter.instruction("inc r10");                                             // advance the media scan index
    emitter.instruction("jmp __rt_sdu_meta_loop_x86");                          // keep scanning
    emitter.label("__rt_sdu_meta_done_x86");
    emitter.instruction("test r8, r8");                                         // any ';'?
    emitter.instruction("jns __rt_sdu_has_semi_x86");                           // parameters follow
    emitter.instruction("test r9, r9");                                         // any '/'?
    emitter.instruction("js __rt_sdu_fail_x86");                                // php: illegal media type (no '/' and no ';')
    emitter.instruction("jmp __rt_sdu_decode_x86");                             // a bare media type
    emitter.label("__rt_sdu_has_semi_x86");
    emitter.instruction("test r9, r9");                                         // any '/'?
    emitter.instruction("js __rt_sdu_lead_semi_x86");                           // no media type before the ';'
    emitter.instruction("cmp r9, r8");                                          // does the type's '/' come first?
    emitter.instruction("jae __rt_sdu_lead_semi_x86");                          // no media type before the ';'
    emitter.instruction("mov r10, r8");                                         // parameters start at the first ';'
    emitter.instruction("jmp __rt_sdu_param_x86");                              // read them
    emitter.label("__rt_sdu_lead_semi_x86");
    emitter.instruction("test r8, r8");                                         // does the media part open with the ';'?
    emitter.instruction("jnz __rt_sdu_fail_x86");                               // php: illegal media type
    emitter.instruction("cmp rcx, 7");                                          // exactly ";base64"?
    emitter.instruction("jne __rt_sdu_fail_x86");                               // php: illegal media type
    emitter.instruction("lea r11, [rax + 1]");                                  // the bytes after the ';'
    emit_base64_word_test_x86_64(emitter, "r11");
    emitter.instruction("mov esi, 1");                                          // the payload is base64
    emitter.instruction("jmp __rt_sdu_decode_x86");                             // decode it

    // -- parameters: r10 sits on a ';' --
    emitter.label("__rt_sdu_param_x86");
    emitter.instruction("cmp r10, rcx");                                        // any parameter left?
    emitter.instruction("jae __rt_sdu_decode_x86");                             // no: decode the payload
    emitter.instruction("inc r10");                                             // skip the ';'
    emitter.instruction("mov r8, -1");                                          // no '=' yet
    emitter.instruction("mov r9, -1");                                          // no ';' yet
    emitter.instruction("mov rdi, r10");                                        // parameter scan index
    emitter.label("__rt_sdu_param_scan_x86");
    emitter.instruction("cmp rdi, rcx");                                        // scanned the media part?
    emitter.instruction("jae __rt_sdu_param_scanned_x86");                      // classify the parameter
    emitter.instruction("movzx r11d, BYTE PTR [rax + rdi]");                    // parameter byte
    emitter.instruction("cmp r11d, 0x3d");                                      // '='?
    emitter.instruction("jne __rt_sdu_param_semi_x86");                         // no: check for ';'
    emitter.instruction("test r8, r8");                                         // already seen a '='?
    emitter.instruction("jns __rt_sdu_param_semi_x86");                         // keep the first '=' only
    emitter.instruction("mov r8, rdi");                                         // first '='
    emitter.label("__rt_sdu_param_semi_x86");
    emitter.instruction("cmp r11d, 0x3b");                                      // ';'?
    emitter.instruction("jne __rt_sdu_param_next_x86");                         // no: next byte
    emitter.instruction("test r9, r9");                                         // already seen a ';'?
    emitter.instruction("jns __rt_sdu_param_next_x86");                         // keep the first ';' only
    emitter.instruction("mov r9, rdi");                                         // first ';'
    emitter.label("__rt_sdu_param_next_x86");
    emitter.instruction("inc rdi");                                             // advance the parameter scan index
    emitter.instruction("jmp __rt_sdu_param_scan_x86");                         // keep scanning
    emitter.label("__rt_sdu_param_scanned_x86");
    emitter.instruction("test r8, r8");                                         // any '='?
    emitter.instruction("js __rt_sdu_base64_x86");                              // no: only ";base64" may close the media part
    emitter.instruction("test r9, r9");                                         // any ';' after this parameter?
    emitter.instruction("js __rt_sdu_decode_x86");                              // no: the last parameter runs to the ','
    emitter.instruction("cmp r9, r8");                                          // does a ';' come before the '='?
    emitter.instruction("jb __rt_sdu_base64_x86");                              // yes: only ";base64" may stand here
    emitter.instruction("mov r10, r9");                                         // the next parameter starts at that ';'
    emitter.instruction("jmp __rt_sdu_param_x86");                              // read it
    emitter.label("__rt_sdu_base64_x86");
    emitter.instruction("mov r11, rcx");                                        // media part length
    emitter.instruction("sub r11, r10");                                        // bytes left in it
    emitter.instruction("cmp r11, 6");                                          // exactly "base64"?
    emitter.instruction("jne __rt_sdu_fail_x86");                               // php: illegal parameter
    emitter.instruction("lea r11, [rax + r10]");                                // the remaining bytes
    emit_base64_word_test_x86_64(emitter, "r11");
    emitter.instruction("mov esi, 1");                                          // the payload is base64

    // -- decode the payload after the ',' --
    emitter.label("__rt_sdu_decode_x86");
    emitter.instruction("lea rax, [rax + rcx + 1]");                            // payload start after the ','
    emitter.instruction("sub rdx, rcx");                                        // bytes from the ','
    emitter.instruction("dec rdx");                                             // payload length
    emitter.instruction("test esi, esi");                                       // a base64 payload?
    emitter.instruction("jz __rt_sdu_url_x86");                                 // no: url-decode it
    emitter.instruction("mov edi, 1");                                          // php decodes data: base64 strictly
    emitter.instruction("call __rt_base64_decode");                             // r8 = 1 and rax/rdx = bytes on success
    emitter.instruction("test r8, r8");                                         // did the payload decode?
    emitter.instruction("jz __rt_sdu_fail_x86");                                // php: unable to decode
    emitter.instruction("jmp __rt_sdu_persist_x86");                            // own the bytes
    emitter.label("__rt_sdu_url_x86");
    emitter.instruction("call __rt_urldecode");                                 // rax/rdx = url-decoded payload
    emitter.label("__rt_sdu_persist_x86");
    emitter.instruction("call __rt_stream_inner_own");                          // rax/rdx = owned payload
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the payload
    emitter.label("__rt_sdu_fail_x86");
    emitter.instruction("xor eax, eax");                                        // null pointer: php refuses the URL
    emitter.instruction("xor edx, edx");                                        // zero failure length
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the failure
}

/// Emits the x86_64 test that the six bytes at `ptr` spell `base64` exactly (php compares
/// with memcmp), jumping to `__rt_sdu_fail_x86` otherwise.
fn emit_base64_word_test_x86_64(emitter: &mut Emitter, ptr: &str) {
    for (index, byte) in b"base64".iter().enumerate() {
        emitter.instruction(&format!("cmp BYTE PTR [{ptr} + {index}], {byte}")); // does this byte match "base64"?
        emitter.instruction("jne __rt_sdu_fail_x86");                           // php: illegal parameter
    }
}

/// Frame of `__rt_stream_php_inner`: path, calling function name, open flags.
const P_PATH: usize = 0;
const P_PATH_LEN: usize = 8;
const P_FN: usize = 16;
const P_FN_LEN: usize = 24;
const P_FLAGS: usize = 32;
const P_FRAME: usize = 64;

/// Emits the AArch64 `__rt_stream_php_inner`: `x1`/`x2` = a `php://` URL other than
/// `memory`, `temp` and `filter/`, `x3`/`x4` = calling function name, `x5` = open flags;
/// returns `x1`/`x2` = owned bytes (for an open-only descriptor, the `_stream_opened` marker
/// carrying the open duplicate), or `x1` = 0 when the stream does not open.
fn emit_php_inner_aarch64(emitter: &mut Emitter) {
    let record = P_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_php_inner ---");
    emitter.label_global("__rt_stream_php_inner");
    emitter.instruction(&format!("sub sp, sp, #{P_FRAME}"));                    // reserve the php:// reader frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{record}]"));             // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{record}"));                    // establish the frame pointer
    emitter.instruction(&format!("stp x1, x2, [sp, #{P_PATH}]"));               // save the URL
    emitter.instruction(&format!("stp x3, x4, [sp, #{P_FN}]"));                 // save the calling function name
    emitter.instruction(&format!("str x5, [sp, #{P_FLAGS}]"));                  // save the open flags
    emit_exact_name_aarch64(emitter, "input", "__rt_spi_input");
    emit_exact_name_aarch64(emitter, "output", "__rt_spi_output");
    for name in DESCRIPTOR_NAMES {
        emit_exact_name_aarch64(emitter, name, "__rt_spi_descriptor");
    }
    emit_ci_prefix_test(emitter, "x1", "x2", 6, "fd/", "__rt_spi_invalid");
    emitter.instruction("b __rt_spi_descriptor");                               // php://fd/N duplicates descriptor N

    // -- an unknown name: php warns under the calling function, then the open fails --
    emitter.label("__rt_spi_invalid");
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(P_FN, P_FN_LEN),
        DiagPart::Text("_stream_diag_call_tail"), DiagPart::Text("_stream_diag_invalid_php_url"),
    ]);
    emitter.instruction("b __rt_spi_fail");                                     // the stream does not open

    // -- php://input: the request body under --web, empty in the CLI --
    emitter.label("__rt_spi_input");
    emitter.instruction("bl __rt_php_input");                                   // x1/x2 = owned body, or x1 = 0 without one
    emitter.instruction("cbnz x1, __rt_spi_return");                            // return the body
    emitter.instruction("b __rt_spi_empty");                                    // no body: an empty stream
    emitter.label("__rt_spi_output");
    emitter.instruction(&format!("ldr x9, [sp, #{P_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("tst x9, #{FLAG_MUST_SEEK}"));                 // must php copy it into a seekable stream?
    emitter.instruction("b.ne __rt_spi_fail");                                  // php://output cannot be copied
    emitter.label("__rt_spi_empty");
    emitter.instruction("mov x1, #0");                                          // no bytes
    emitter.instruction("mov x2, #0");                                          // zero length
    elephc_memoir::strings::str_persist::emit_persist_prepared(emitter);                                 // owned empty string
    emitter.instruction("b __rt_spi_return");                                   // return it

    // -- standard streams and fd/N: a quiet duplicate, read to its end --
    emitter.label("__rt_spi_descriptor");
    abi::emit_symbol_address(emitter, "x9", "_stream_open_quiet");
    emitter.instruction("mov x10, #1");                                         // silence the opener's fd/N warnings
    emitter.instruction("str x10, [x9]");                                       // php's inner opens do not report them
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_PATH}]"));               // the URL
    abi::emit_symbol_address(emitter, "x3", "_stream_mode_rb");
    emitter.instruction("mov x4, #2");                                          // mode "rb"
    emitter.instruction("bl __rt_fopen_php_url");                               // x0 = owned duplicate, or -1
    abi::emit_symbol_address(emitter, "x9", "_stream_open_quiet");
    emitter.instruction("str xzr, [x9]");                                       // later opens report again
    emitter.instruction("cmp x0, #0");                                          // did the stream open?
    emitter.instruction("b.lt __rt_spi_fail");                                  // no: the wrapper does not open
    elephc_memoir::buffers::stream_opened::emit_encode_fd(emitter, "x0", "x2");                                      // the marker carries the duplicate
    elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "x1");
    emitter.instruction(&format!("ldr x9, [sp, #{P_FLAGS}]"));                  // reload the open flags
    emitter.instruction(&format!("mov x10, #{}", FLAG_OPEN_ONLY | FLAG_KEEP_OPEN)); // the flags that keep it unread
    emitter.instruction("tst x9, x10");                                         // only opening it?
    emitter.instruction("b.ne __rt_spi_return");                                // yes: it stays open, unread
    emitter.instruction("bl __rt_stream_opened_take");                          // x1/x2 = every remaining byte, owned; closed
    emitter.instruction("b __rt_spi_return");                                   // return them
    emitter.label("__rt_spi_fail");
    emitter.instruction("mov x1, #0");                                          // null pointer = open failure
    emitter.instruction("mov x2, #0");                                          // zero failure length
    emitter.label("__rt_spi_return");
    emitter.instruction(&format!("ldp x29, x30, [sp, #{record}]"));             // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{P_FRAME}"));                    // release the frame
    emitter.instruction("ret");                                                 // return the bytes or null
}

/// Emits the AArch64 test that the saved `php://` URL names exactly `name` (ASCII
/// case-insensitive), branching to `target` on a match. Reloads the URL into `x1`/`x2`.
fn emit_exact_name_aarch64(emitter: &mut Emitter, name: &str, target: &str) {
    let next = format!("__rt_spi_not_{name}");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{P_PATH}]"));               // reload the URL
    emitter.instruction(&format!("cmp x2, #{}", 6 + name.len()));               // exactly "php://" plus this name?
    emitter.instruction(&format!("b.ne {next}"));                               // no: another name
    emit_ci_prefix_test(emitter, "x1", "x2", 6, name, &next);
    emitter.instruction(&format!("b {target}"));                                // this stream name
    emitter.label(&next);
}

/// Emits the x86_64 `__rt_stream_php_inner`: `rax`/`rdx` = a `php://` URL other than
/// `memory`, `temp` and `filter/`, `rdi`/`rsi` = calling function name, `rcx` = open flags;
/// returns `rax`/`rdx` as on AArch64.
fn emit_php_inner_x86_64(emitter: &mut Emitter) {
    let locals = P_FRAME - 16;
    emitter.blank();
    emitter.comment("--- runtime: stream_php_inner ---");
    emitter.label_global("__rt_stream_php_inner");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction(&format!("sub rsp, {locals}"));                         // reserve the frame, 16-byte aligned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_PATH}], rax"));       // save the URL pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_PATH_LEN}], rdx"));   // save the URL length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_FN}], rdi"));         // save the calling function name pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_FN_LEN}], rsi"));     // save the calling function name length
    emitter.instruction(&format!("mov QWORD PTR [rsp + {P_FLAGS}], rcx"));      // save the open flags
    emit_exact_name_x86_64(emitter, "input", "__rt_spi_input_x86");
    emit_exact_name_x86_64(emitter, "output", "__rt_spi_output_x86");
    for name in DESCRIPTOR_NAMES {
        emit_exact_name_x86_64(emitter, name, "__rt_spi_descriptor_x86");
    }
    emit_ci_prefix_test(emitter, "rax", "rdx", 6, "fd/", "__rt_spi_invalid_x86");
    emitter.instruction("jmp __rt_spi_descriptor_x86");                         // php://fd/N duplicates descriptor N

    // -- an unknown name: php warns under the calling function, then the open fails --
    emitter.label("__rt_spi_invalid_x86");
    emit_diag(emitter, &[
        DiagPart::Text("_stream_diag_warning"), DiagPart::Slot(P_FN, P_FN_LEN),
        DiagPart::Text("_stream_diag_call_tail"), DiagPart::Text("_stream_diag_invalid_php_url"),
    ]);
    emitter.instruction("jmp __rt_spi_fail_x86");                               // the stream does not open

    // -- php://input: the request body under --web, empty in the CLI --
    emitter.label("__rt_spi_input_x86");
    emitter.instruction("call __rt_php_input");                                 // rax/rdx = owned body, or rax = 0 without one
    emitter.instruction("test rax, rax");                                       // was there a body?
    emitter.instruction("jnz __rt_spi_return_x86");                             // return it
    emitter.instruction("jmp __rt_spi_empty_x86");                              // no body: an empty stream
    emitter.label("__rt_spi_output_x86");
    emitter.instruction(&format!("test QWORD PTR [rsp + {P_FLAGS}], {FLAG_MUST_SEEK}")); // must php copy it into a seekable stream?
    emitter.instruction("jnz __rt_spi_fail_x86");                               // php://output cannot be copied
    emitter.label("__rt_spi_empty_x86");
    emitter.instruction("xor eax, eax");                                        // no bytes
    emitter.instruction("xor edx, edx");                                        // zero length
    elephc_memoir::strings::str_persist::emit_persist_prepared(emitter);                               // owned empty string
    emitter.instruction("jmp __rt_spi_return_x86");                             // return it

    // -- standard streams and fd/N: a quiet duplicate, read to its end --
    emitter.label("__rt_spi_descriptor_x86");
    abi::emit_symbol_address(emitter, "r9", "_stream_open_quiet");
    emitter.instruction("mov QWORD PTR [r9], 1");                               // silence the opener's fd/N warnings
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_PATH}]"));       // the URL pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_PATH_LEN}]"));   // the URL length
    abi::emit_symbol_address(emitter, "rdi", "_stream_mode_rb");
    emitter.instruction("mov esi, 2");                                          // mode "rb"
    emitter.instruction("call __rt_fopen_php_url");                             // rax = owned duplicate, or -1
    abi::emit_symbol_address(emitter, "r9", "_stream_open_quiet");
    emitter.instruction("mov QWORD PTR [r9], 0");                               // later opens report again
    emitter.instruction("test rax, rax");                                       // did the stream open?
    emitter.instruction("js __rt_spi_fail_x86");                                // no: the wrapper does not open
    elephc_memoir::buffers::stream_opened::emit_encode_fd(emitter, "rax", "rdx");                                  // the marker carries the duplicate
    elephc_memoir::buffers::stream_opened::emit_marker_address(emitter, "rax");
    emitter.instruction(&format!("test QWORD PTR [rsp + {P_FLAGS}], {}", FLAG_OPEN_ONLY | FLAG_KEEP_OPEN)); // only opening it?
    emitter.instruction("jnz __rt_spi_return_x86");                             // yes: it stays open, unread
    emitter.instruction("call __rt_stream_opened_take");                        // rax/rdx = every remaining byte, owned; closed
    emitter.instruction("jmp __rt_spi_return_x86");                             // return them
    emitter.label("__rt_spi_fail_x86");
    emitter.instruction("xor eax, eax");                                        // null pointer = open failure
    emitter.instruction("xor edx, edx");                                        // zero failure length
    emitter.label("__rt_spi_return_x86");
    emitter.instruction("leave");                                               // release the frame and restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the bytes or null
}

/// Emits the x86_64 test that the saved `php://` URL names exactly `name` (ASCII
/// case-insensitive), jumping to `target` on a match. Reloads the URL into `rax`/`rdx`.
fn emit_exact_name_x86_64(emitter: &mut Emitter, name: &str, target: &str) {
    let next = format!("__rt_spi_not_{name}_x86");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {P_PATH}]"));       // reload the URL pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {P_PATH_LEN}]"));   // reload the URL length
    emitter.instruction(&format!("cmp rdx, {}", 6 + name.len()));               // exactly "php://" plus this name?
    emitter.instruction(&format!("jne {next}"));                                // no: another name
    emit_ci_prefix_test(emitter, "rax", "rdx", 6, name, &next);
    emitter.instruction(&format!("jmp {target}"));                              // this stream name
    emitter.label(&next);
}
