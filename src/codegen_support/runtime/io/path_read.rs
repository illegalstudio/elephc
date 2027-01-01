//! Purpose:
//! Emits the shared "open a path for reading" layer of the path-reading builtins: one entry that
//! reads a path or stream URL whole through the run-time dispatch of `file_get_contents()`, the
//! stream-URL prelude that dispatch starts with, and `readfile()`'s dispatch over it.
//!
//! Called from:
//! - The `file_get_contents()`, `file()`, `readfile()` and `hash_file()` lowerings, through
//!   `__rt_path_read_contents`, `__rt_file` (its stream-dispatch selector) and `__rt_readfile_any`.
//! - `__rt_file_get_contents_maybe_url`, whose head calls `__rt_stream_path_hook`.
//! - `crate::codegen_support::runtime::emitters` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - The caller's PHP function name lives in `_stream_reader_fn` (`[pointer, length]`) while the
//!   read runs, so the stream layer's diagnostics name `file()`, `readfile()` or `hash_file()` as
//!   php does. The previous value is put back afterwards, so a user wrapper that reads a path
//!   while serving another read leaves the outer name in place; an empty slot names
//!   `file_get_contents`.
//! - `__rt_stream_path_hook` reads `compress.zlib://`, `compress.bzip2://` and `php://filter/`
//!   through `__rt_stream_url_contents`, every other built-in `php://` stream through
//!   `__rt_stream_php_inner` (a fresh `php://memory` or `php://temp` stream reads empty, as php's
//!   does), and strips a local `file://` scheme. Schemes match without regard to ASCII case, as
//!   php's wrapper lookup does; a scheme a registered user wrapper owns is left to that wrapper.
//! - `__rt_readfile_any` keeps `readfile()`'s streaming readers for a user wrapper and a plain
//!   path; a stream URL is read whole through `__rt_path_read_contents`, then written out.

use super::stream_url_contents::{emit_ci_prefix_test, emit_diag, text_len, DiagPart};
use crate::codegen_support::{abi, emit::Emitter, platform::Arch, platform::Target};

/// Emits the `_stream_reader_fn` slot: the `[pointer, length]` name of the PHP function whose
/// path read is running, or zeros when `file_get_contents()` (or nothing) is reading.
pub(crate) fn emit_path_read_data(out: &mut String, target: Target) {
    out.push_str(&crate::codegen_support::data_section::comm_directive("_stream_reader_fn", 16, target));
}

/// Emits every routine of the shared path-read layer for the active target.
pub fn emit_path_read(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_reader_name_x86_64(emitter);
        emit_path_read_contents_x86_64(emitter);
        emit_path_hook_x86_64(emitter);
        emit_readfile_any_x86_64(emitter);
    } else {
        emit_reader_name_aarch64(emitter);
        emit_path_read_contents_aarch64(emitter);
        emit_path_hook_aarch64(emitter);
        emit_readfile_any_aarch64(emitter);
    }
}

/// Emits the AArch64 `__rt_stream_reader_name`: `x3`/`x4` = the running reader's PHP function
/// name, `file_get_contents` when none is published. A leaf clobbering `x9` only.
fn emit_reader_name_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_reader_name ---");
    emitter.label_global("__rt_stream_reader_name");
    abi::emit_symbol_address(emitter, "x9", "_stream_reader_fn");
    emitter.instruction("ldp x3, x4, [x9]");                                    // the published reader name
    emitter.instruction("cbnz x3, __rt_srn_done");                              // a reader published its name
    abi::emit_symbol_address(emitter, "x3", "_stream_fn_file_get_contents");
    abi::emit_load_int_immediate(emitter, "x4", text_len("_stream_fn_file_get_contents") as i64);
    emitter.label("__rt_srn_done");
    emitter.instruction("ret");                                                 // return the name in x3/x4
}

/// Emits the x86_64 `__rt_stream_reader_name`: `rdi`/`rsi` = the running reader's PHP function
/// name, `file_get_contents` when none is published. A leaf clobbering `r9` only.
fn emit_reader_name_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_reader_name ---");
    emitter.label_global("__rt_stream_reader_name");
    abi::emit_symbol_address(emitter, "r9", "_stream_reader_fn");
    emitter.instruction("mov rdi, QWORD PTR [r9]");                             // the published reader name pointer
    emitter.instruction("mov rsi, QWORD PTR [r9 + 8]");                         // the published reader name length
    emitter.instruction("test rdi, rdi");                                       // did a reader publish its name?
    emitter.instruction("jnz __rt_srn_done");                                   // yes: return it
    abi::emit_symbol_address(emitter, "rdi", "_stream_fn_file_get_contents");
    abi::emit_load_int_immediate(emitter, "rsi", text_len("_stream_fn_file_get_contents") as i64);
    emitter.label("__rt_srn_done");
    emitter.instruction("ret");                                                 // return the name in rdi/rsi
}

/// Emits the AArch64 `__rt_path_read_contents`: `x1`/`x2` = path or URL, `x3`/`x4` = the calling
/// PHP function's name; returns `x1`/`x2` = the owned bytes, or `x1` = 0 when the read failed.
fn emit_path_read_contents_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: path_read_contents ---");
    emitter.label_global("__rt_path_read_contents");
    emitter.instruction("sub sp, sp, #32");                                     // reserve the saved-name frame
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the frame pointer
    abi::emit_symbol_address(emitter, "x9", "_stream_reader_fn");
    emitter.instruction("ldp x10, x11, [x9]");                                  // the name an enclosing read published
    emitter.instruction("stp x10, x11, [sp, #0]");                              // keep it to put back afterwards
    emitter.instruction("stp x3, x4, [x9]");                                    // publish this reader's name
    emitter.instruction("bl __rt_file_get_contents_maybe_url");                 // x1/x2 = owned bytes or null
    abi::emit_symbol_address(emitter, "x9", "_stream_reader_fn");
    emitter.instruction("ldp x10, x11, [sp, #0]");                              // the enclosing read's name
    emitter.instruction("stp x10, x11, [x9]");                                  // put it back
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("ret");                                                 // return the bytes or null
}

/// Emits the x86_64 `__rt_path_read_contents`: `rax`/`rdx` = path or URL, `rdi`/`rsi` = the
/// calling PHP function's name; returns `rax`/`rdx` = the owned bytes, or `rax` = 0.
fn emit_path_read_contents_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: path_read_contents ---");
    emitter.label_global("__rt_path_read_contents");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve the saved-name slots, 16-byte aligned
    abi::emit_symbol_address(emitter, "r9", "_stream_reader_fn");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // the name pointer an enclosing read published
    emitter.instruction("mov QWORD PTR [rsp], r10");                            // keep it to put back afterwards
    emitter.instruction("mov r10, QWORD PTR [r9 + 8]");                         // the name length an enclosing read published
    emitter.instruction("mov QWORD PTR [rsp + 8], r10");                        // keep it to put back afterwards
    emitter.instruction("mov QWORD PTR [r9], rdi");                             // publish this reader's name pointer
    emitter.instruction("mov QWORD PTR [r9 + 8], rsi");                         // publish this reader's name length
    emitter.instruction("call __rt_file_get_contents_maybe_url");               // rax/rdx = owned bytes or null
    abi::emit_symbol_address(emitter, "r9", "_stream_reader_fn");
    emitter.instruction("mov r10, QWORD PTR [rsp]");                            // the enclosing read's name pointer
    emitter.instruction("mov QWORD PTR [r9], r10");                             // put it back
    emitter.instruction("mov r10, QWORD PTR [rsp + 8]");                        // the enclosing read's name length
    emitter.instruction("mov QWORD PTR [r9 + 8], r10");                         // put it back
    emitter.instruction("add rsp, 16");                                         // release the saved-name slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the bytes or null
}

// Frame of `__rt_stream_path_hook`: the path and the reader name, read by `emit_diag`.
const H_PATH: usize = 0;
const H_PATH_LEN: usize = 8;
const H_FN: usize = 16;
const H_FN_LEN: usize = 24;

/// The warning php prints when a `php://` stream does not open for a reader:
/// `Warning: NAME(URL): Failed to open stream: operation failed`.
const OPEN_FAILED_PARTS: [DiagPart; 5] = [
    DiagPart::Text("_stream_diag_warning"),
    DiagPart::Slot(H_FN, H_FN_LEN),
    DiagPart::Text("_stream_diag_open_paren"),
    DiagPart::Slot(H_PATH, H_PATH_LEN),
    DiagPart::Text("_stream_diag_open_failed"),
];

/// Emits the AArch64 `__rt_stream_path_hook`: `x1`/`x2` = path. Returns `x0` = 1 with
/// `x1`/`x2` = the owned bytes (or `x1` = 0 after a failed open) when this layer read the path,
/// or `x0` = 0 with `x1`/`x2` = the path the scheme dispatch continues with (a local `file://`
/// URL without its scheme).
fn emit_path_hook_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_path_hook ---");
    emitter.label_global("__rt_stream_path_hook");
    emitter.instruction("sub sp, sp, #48");                                     // reserve the path and name slots
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the frame pointer
    emitter.instruction(&format!("stp x1, x2, [sp, #{H_PATH}]"));               // save the path
    emitter.instruction("bl __rt_stream_reader_name");                          // x3/x4 = the reader's PHP function name
    emitter.instruction(&format!("stp x3, x4, [sp, #{H_FN}]"));                 // save it for the readers and warnings
    emitter.instruction("bl __rt_stream_url_kind");                             // x0 = wrapper kind of the path
    emitter.instruction("cbz x0, __rt_sph_other");                              // not a compress or filter URL
    emitter.instruction(&format!("ldp x3, x4, [sp, #{H_FN}]"));                 // the reader's name
    emitter.instruction("mov x5, #0");                                          // an outer open warns on failure
    emitter.instruction("bl __rt_stream_url_contents");                         // x1/x2 = decoded bytes or null
    emitter.instruction("b __rt_sph_handled");                                  // this layer read the path

    emitter.label("__rt_sph_other");
    emitter.instruction("bl __rt_stream_builtin_scheme");                       // x0 = 0 when a user wrapper owns the scheme
    emitter.instruction("cbz x0, __rt_sph_pass");                               // the wrapper reads its own URLs
    emitter.instruction(&format!("ldp x1, x2, [sp, #{H_PATH}]"));               // reload the path
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "php://", "__rt_sph_not_php");
    emitter.instruction("cmp x2, #12");                                         // exactly strlen("php://memory")?
    emitter.instruction("b.ne __rt_sph_not_memory");                            // no: try php://temp
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "php://memory", "__rt_sph_not_memory");
    emitter.instruction("b __rt_sph_empty");                                    // a fresh memory stream is empty
    emitter.label("__rt_sph_not_memory");
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "php://temp", "__rt_sph_php_stream");
    emitter.instruction("b __rt_sph_empty");                                    // a fresh temp stream is empty
    emitter.label("__rt_sph_php_stream");
    emitter.instruction(&format!("ldp x3, x4, [sp, #{H_FN}]"));                 // the reader's name
    emitter.instruction("mov x5, #0");                                          // read the stream whole
    emitter.instruction("bl __rt_stream_php_inner");                            // x1/x2 = owned bytes, or x1 = 0
    emitter.instruction("cbnz x1, __rt_sph_handled");                           // the stream opened and was read
    emit_diag(emitter, &OPEN_FAILED_PARTS);
    emitter.instruction("mov x1, #0");                                          // null pointer = PHP false
    emitter.instruction("mov x2, #0");                                          // zero failure length
    emitter.instruction("b __rt_sph_handled");                                  // this layer answered the read
    emitter.label("__rt_sph_empty");
    emitter.instruction("mov x0, #8");                                          // smallest owned block
    emitter.instruction("bl __rt_stream_out_alloc");                            // owned empty string
    emitter.instruction("mov x1, x0");                                          // return the empty string pointer
    emitter.instruction("mov x2, #0");                                          // and a zero length
    emitter.instruction("b __rt_sph_handled");                                  // this layer read the path

    // -- a local file:// URL continues as its path; a remote host keeps the plain reader's failure --
    emitter.label("__rt_sph_not_php");
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "file://localhost/", "__rt_sph_not_localhost");
    emitter.instruction("add x1, x1, #16");                                     // keep the path from its leading slash
    emitter.instruction("sub x2, x2, #16");                                     // local path length
    emitter.instruction("b __rt_sph_continue");                                 // the dispatch reads the local path
    emitter.label("__rt_sph_not_localhost");
    emit_ci_prefix_test(emitter, "x1", "x2", 0, "file:///", "__rt_sph_pass");
    emitter.instruction("add x1, x1, #7");                                      // keep the path from its leading slash
    emitter.instruction("sub x2, x2, #7");                                      // local path length
    emitter.instruction("b __rt_sph_continue");                                 // the dispatch reads the local path
    emitter.label("__rt_sph_pass");
    emitter.instruction(&format!("ldp x1, x2, [sp, #{H_PATH}]"));               // the path, unchanged
    emitter.label("__rt_sph_continue");
    emitter.instruction("mov x0, #0");                                          // the scheme dispatch continues
    emitter.instruction("b __rt_sph_return");                                   // return the path to continue with
    emitter.label("__rt_sph_handled");
    emitter.instruction("mov x0, #1");                                          // this layer answered the read
    emitter.label("__rt_sph_return");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return to the scheme dispatch
}

/// Emits the x86_64 `__rt_stream_path_hook`: `rax`/`rdx` = path. Returns `r8` = 1 with
/// `rax`/`rdx` = the owned bytes (or `rax` = 0) when this layer read the path, or `r8` = 0 with
/// `rax`/`rdx` = the path the scheme dispatch continues with.
fn emit_path_hook_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stream_path_hook ---");
    emitter.label_global("__rt_stream_path_hook");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 32");                                         // reserve the path and name slots, 16-byte aligned
    emitter.instruction(&format!("mov QWORD PTR [rsp + {H_PATH}], rax"));       // save the path pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {H_PATH_LEN}], rdx"));   // save the path length
    emitter.instruction("call __rt_stream_reader_name");                        // rdi/rsi = the reader's PHP function name
    emitter.instruction(&format!("mov QWORD PTR [rsp + {H_FN}], rdi"));         // save the name pointer
    emitter.instruction(&format!("mov QWORD PTR [rsp + {H_FN_LEN}], rsi"));     // save the name length
    emitter.instruction("call __rt_stream_url_kind");                           // r8 = wrapper kind of the path
    emitter.instruction("test r8, r8");                                         // a compress or filter URL?
    emitter.instruction("jz __rt_sph_other");                                   // no
    emitter.instruction("xor ecx, ecx");                                        // an outer open warns on failure
    emitter.instruction("call __rt_stream_url_contents");                       // rax/rdx = decoded bytes or null
    emitter.instruction("jmp __rt_sph_handled");                                // this layer read the path

    emitter.label("__rt_sph_other");
    emitter.instruction("call __rt_stream_builtin_scheme");                     // r8 = 0 when a user wrapper owns the scheme
    emitter.instruction("test r8, r8");                                         // a user wrapper's scheme?
    emitter.instruction("jz __rt_sph_pass");                                    // the wrapper reads its own URLs
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {H_PATH}]"));       // reload the path pointer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {H_PATH_LEN}]"));   // reload the path length
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "php://", "__rt_sph_not_php");
    emitter.instruction("cmp rdx, 12");                                         // exactly strlen("php://memory")?
    emitter.instruction("jne __rt_sph_not_memory");                             // no: try php://temp
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "php://memory", "__rt_sph_not_memory");
    emitter.instruction("jmp __rt_sph_empty");                                  // a fresh memory stream is empty
    emitter.label("__rt_sph_not_memory");
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "php://temp", "__rt_sph_php_stream");
    emitter.instruction("jmp __rt_sph_empty");                                  // a fresh temp stream is empty
    emitter.label("__rt_sph_php_stream");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {H_FN}]"));         // the reader's name pointer
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {H_FN_LEN}]"));     // the reader's name length
    emitter.instruction("xor ecx, ecx");                                        // read the stream whole
    emitter.instruction("call __rt_stream_php_inner");                          // rax/rdx = owned bytes, or rax = 0
    emitter.instruction("test rax, rax");                                       // did the stream open?
    emitter.instruction("jnz __rt_sph_handled");                                // yes: return its bytes
    emit_diag(emitter, &OPEN_FAILED_PARTS);
    emitter.instruction("xor eax, eax");                                        // null pointer = PHP false
    emitter.instruction("xor edx, edx");                                        // zero failure length
    emitter.instruction("jmp __rt_sph_handled");                                // this layer answered the read
    emitter.label("__rt_sph_empty");
    emitter.instruction("mov eax, 8");                                          // smallest owned block
    emitter.instruction("call __rt_stream_out_alloc");                          // owned empty string
    emitter.instruction("xor edx, edx");                                        // with a zero length
    emitter.instruction("jmp __rt_sph_handled");                                // this layer read the path

    // -- a local file:// URL continues as its path; a remote host keeps the plain reader's failure --
    emitter.label("__rt_sph_not_php");
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "file://localhost/", "__rt_sph_not_localhost");
    emitter.instruction("add rax, 16");                                         // keep the path from its leading slash
    emitter.instruction("sub rdx, 16");                                         // local path length
    emitter.instruction("jmp __rt_sph_continue");                               // the dispatch reads the local path
    emitter.label("__rt_sph_not_localhost");
    emit_ci_prefix_test(emitter, "rax", "rdx", 0, "file:///", "__rt_sph_pass");
    emitter.instruction("add rax, 7");                                          // keep the path from its leading slash
    emitter.instruction("sub rdx, 7");                                          // local path length
    emitter.instruction("jmp __rt_sph_continue");                               // the dispatch reads the local path
    emitter.label("__rt_sph_pass");
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {H_PATH}]"));       // the path pointer, unchanged
    emitter.instruction(&format!("mov rdx, QWORD PTR [rsp + {H_PATH_LEN}]"));   // the path length, unchanged
    emitter.label("__rt_sph_continue");
    emitter.instruction("xor r8d, r8d");                                        // the scheme dispatch continues
    emitter.instruction("jmp __rt_sph_return");                                 // return the path to continue with
    emitter.label("__rt_sph_handled");
    emitter.instruction("mov r8d, 1");                                          // this layer answered the read
    emitter.label("__rt_sph_return");
    emitter.instruction("add rsp, 32");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the scheme dispatch
}

/// Emits the AArch64 `__rt_readfile_any`: `x1`/`x2` = path; returns `x0` = the byte count
/// written, `-1` after a failed read, or `-2` when the path did not open (PHP `false`).
fn emit_readfile_any_aarch64(emitter: &mut Emitter) {
    let name_len = text_len("_stream_fn_readfile") as i64;
    emitter.blank();
    emitter.comment("--- runtime: readfile_any ---");
    emitter.label_global("__rt_readfile_any");
    emitter.instruction("sub sp, sp, #32");                                     // reserve the path slots
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the frame pointer
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save the path
    emitter.instruction("mov x0, x1");                                          // path pointer for the user-wrapper probe
    emitter.instruction("mov x1, x2");                                          // path length for the user-wrapper probe
    emitter.instruction("bl __rt_path_is_wrapper");                             // does a registered user wrapper own the scheme?
    emitter.instruction("cbnz x0, __rt_rfa_wrapper");                           // yes: stream it through the wrapper
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // reload the path
    emit_scheme_scan_aarch64(emitter, "__rt_rfa_plain", "__rt_rfa_url");
    emitter.label("__rt_rfa_url");
    abi::emit_symbol_address(emitter, "x3", "_stream_fn_readfile");
    abi::emit_load_int_immediate(emitter, "x4", name_len);
    emitter.instruction("bl __rt_path_read_contents");                          // x1/x2 = the URL's bytes, or x1 = 0
    emitter.instruction("cbz x1, __rt_rfa_fail");                               // the URL did not open
    emitter.instruction("stp x1, x2, [sp, #0]");                                // keep the bytes to release after the write
    emitter.instruction("bl __rt_vd_write");                                    // write x1/x2 through the ob/web-aware stdout sink
    emitter.instruction("ldr x0, [sp, #0]");                                    // the owned bytes
    emitter.instruction("bl __rt_heap_free_safe");                              // release them
    emitter.instruction("ldr x0, [sp, #8]");                                    // the byte count written
    emitter.instruction("b __rt_rfa_return");                                   // return it
    emitter.label("__rt_rfa_wrapper");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // reload the wrapper URL
    emitter.instruction("bl __rt_readfile_wrapper");                            // x0 = bytes streamed or -2
    emitter.instruction("b __rt_rfa_return");                                   // return its count
    emitter.label("__rt_rfa_plain");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // reload the plain path
    emitter.instruction("bl __rt_readfile");                                    // x0 = bytes streamed, -1 or -2
    emitter.instruction("b __rt_rfa_return");                                   // return its count
    emitter.label("__rt_rfa_fail");
    emitter.instruction("mov x0, #-2");                                         // open failure: PHP false
    emitter.label("__rt_rfa_return");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("ret");                                                 // return the byte count or sentinel
}

/// Emits the x86_64 `__rt_readfile_any`: `rax`/`rdx` = path; returns `rax` as on AArch64.
fn emit_readfile_any_x86_64(emitter: &mut Emitter) {
    let name_len = text_len("_stream_fn_readfile") as i64;
    emitter.blank();
    emitter.comment("--- runtime: readfile_any ---");
    emitter.label_global("__rt_readfile_any");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve the path slots, 16-byte aligned
    emitter.instruction("mov QWORD PTR [rsp], rax");                            // save the path pointer
    emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                        // save the path length
    emitter.instruction("mov rdi, rax");                                        // path pointer for the user-wrapper probe
    emitter.instruction("mov rsi, rdx");                                        // path length for the user-wrapper probe
    emitter.instruction("call __rt_path_is_wrapper");                           // does a registered user wrapper own the scheme?
    emitter.instruction("test rax, rax");                                       // a user wrapper's scheme?
    emitter.instruction("jnz __rt_rfa_wrapper");                                // yes: stream it through the wrapper
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // reload the path pointer
    emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                        // reload the path length
    emit_scheme_scan_x86_64(emitter, "__rt_rfa_plain", "__rt_rfa_url");
    emitter.label("__rt_rfa_url");
    abi::emit_symbol_address(emitter, "rdi", "_stream_fn_readfile");
    abi::emit_load_int_immediate(emitter, "rsi", name_len);
    emitter.instruction("call __rt_path_read_contents");                        // rax/rdx = the URL's bytes, or rax = 0
    emitter.instruction("test rax, rax");                                       // did the URL open?
    emitter.instruction("jz __rt_rfa_fail");                                    // no: PHP false
    emitter.instruction("mov QWORD PTR [rsp], rax");                            // keep the bytes to release after the write
    emitter.instruction("mov QWORD PTR [rsp + 8], rdx");                        // keep the byte count to return
    emitter.instruction("mov rsi, rax");                                        // bytes for the stdout sink
    emitter.instruction("call __rt_vd_write");                                  // write rsi/rdx through the ob/web-aware stdout sink
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // the owned bytes
    emitter.instruction("call __rt_heap_free_safe");                            // release them
    emitter.instruction("mov rax, QWORD PTR [rsp + 8]");                        // the byte count written
    emitter.instruction("jmp __rt_rfa_return");                                 // return it
    emitter.label("__rt_rfa_wrapper");
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // reload the wrapper URL pointer
    emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                        // reload the wrapper URL length
    emitter.instruction("call __rt_readfile_wrapper");                          // rax = bytes streamed or -2
    emitter.instruction("jmp __rt_rfa_return");                                 // return its count
    emitter.label("__rt_rfa_plain");
    emitter.instruction("mov rax, QWORD PTR [rsp]");                            // reload the plain path pointer
    emitter.instruction("mov rdx, QWORD PTR [rsp + 8]");                        // reload the plain path length
    emitter.instruction("call __rt_readfile");                                  // rax = bytes streamed, -1 or -2
    emitter.instruction("jmp __rt_rfa_return");                                 // return its count
    emitter.label("__rt_rfa_fail");
    emitter.instruction("mov rax, -2");                                         // open failure: PHP false
    emitter.label("__rt_rfa_return");
    emitter.instruction("add rsp, 16");                                         // release the path slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the byte count or sentinel
}

/// Emits an AArch64 scan of the path `x1`/`x2` for a `://` separator past the shortest wrapper
/// scheme: branches to `url` when one is found, else to `plain`. Clobbers `x9`-`x12`.
fn emit_scheme_scan_aarch64(emitter: &mut Emitter, plain: &str, url: &str) {
    emitter.instruction(&format!("mov x9, #{}", super::MIN_WRAPPER_SCHEME_LEN)); // scan from the shortest scheme's separator
    emitter.label("__rt_rfa_scan");
    emitter.instruction("add x10, x9, #3");                                     // end of a "://" at the scan index
    emitter.instruction("cmp x10, x2");                                         // does it fit in the path?
    emitter.instruction(&format!("b.hi {plain}"));                              // no separator: a plain path
    emitter.instruction("add x11, x1, x9");                                     // candidate separator address
    emitter.instruction("ldrb w12, [x11]");                                     // candidate ':'
    emitter.instruction("cmp w12, #0x3a");                                      // ':'?
    emitter.instruction("b.ne __rt_rfa_scan_next");                             // no: keep scanning
    emitter.instruction("ldrb w12, [x11, #1]");                                 // candidate first '/'
    emitter.instruction("cmp w12, #0x2f");                                      // '/'?
    emitter.instruction("b.ne __rt_rfa_scan_next");                             // no: keep scanning
    emitter.instruction("ldrb w12, [x11, #2]");                                 // candidate second '/'
    emitter.instruction("cmp w12, #0x2f");                                      // '/'?
    emitter.instruction(&format!("b.eq {url}"));                                // a scheme: read it as a stream URL
    emitter.label("__rt_rfa_scan_next");
    emitter.instruction("add x9, x9, #1");                                      // advance the scan index
    emitter.instruction("b __rt_rfa_scan");                                     // keep scanning
}

/// Emits the x86_64 scan of the path `rax`/`rdx` for a `://` separator: branches to `url` when
/// one is found, else to `plain`. Clobbers `r9`-`r10`.
fn emit_scheme_scan_x86_64(emitter: &mut Emitter, plain: &str, url: &str) {
    emitter.instruction(&format!("mov r9, {}", super::MIN_WRAPPER_SCHEME_LEN)); // scan from the shortest scheme's separator
    emitter.label("__rt_rfa_scan");
    emitter.instruction("lea r10, [r9 + 3]");                                   // end of a "://" at the scan index
    emitter.instruction("cmp r10, rdx");                                        // does it fit in the path?
    emitter.instruction(&format!("ja {plain}"));                                // no separator: a plain path
    emitter.instruction("cmp BYTE PTR [rax + r9], 0x3a");                       // ':'?
    emitter.instruction("jne __rt_rfa_scan_next");                              // no: keep scanning
    emitter.instruction("cmp BYTE PTR [rax + r9 + 1], 0x2f");                   // '/'?
    emitter.instruction("jne __rt_rfa_scan_next");                              // no: keep scanning
    emitter.instruction("cmp BYTE PTR [rax + r9 + 2], 0x2f");                   // '/'?
    emitter.instruction(&format!("je {url}"));                                  // a scheme: read it as a stream URL
    emitter.label("__rt_rfa_scan_next");
    emitter.instruction("inc r9");                                              // advance the scan index
    emitter.instruction("jmp __rt_rfa_scan");                                   // keep scanning
}
