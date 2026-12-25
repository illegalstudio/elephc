//! Purpose:
//! Emits the runtime `phar://` read helpers: `__rt_phar_read_entry`, which reads
//! and parses a PHAR archive at run time and materializes a named entry as a
//! readable stream, `__rt_phar_url_stat`, php's phar `url_stat` through the
//! bridge, and `__rt_fopen_maybe_phar`, the `fopen` gate that
//! routes a non-literal `phar://...` read URL to it, and write-mode URLs to
//! the PHAR writer's dynamic URL open helper.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` (and the minimal x86
//!   runtime) via `crate::codegen_support::runtime::io`.
//! - `__rt_fopen_maybe_phar` is called by the `fopen` lowering's generic
//!   (non-literal-URL) path instead of `__rt_fopen`. It first routes any
//!   `php://` URL (scheme matched ASCII case-insensitively) to
//!   `__rt_fopen_php_url`, then `phar://` URLs to the PHAR helpers.
//! - `__rt_phar_url_stat` is called by `__rt_stream_include_open` for a `phar://`
//!   `include_path` candidate whose entry did not read.
//!
//! Key details:
//! - This is the runtime counterpart to the compile-time `extract_phar_entry`
//!   (`src/codegen_support/phar_stream.rs`). Literal `phar://` URLs still take
//!   the compile-time fast path (bytes embedded in the binary); only non-literal
//!   URLs reach here. The authenticating Rust bridge owns native, tar, ZIP, and
//!   whole-archive compressed reads; a missing bridge fails closed instead of
//!   entering the legacy assembly parser. Runtime write opens preserve the full
//!   URL until `fclose()` so the native bridge can split archive and entry names.
//! - Successful bridge reads tail-call `__rt_data_stream`, which writes the
//!   matched bytes to an unlinked tmpfile and rewinds it so the resulting file
//!   descriptor behaves like any other readable stream.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use super::file_get_contents::FILE_GET_CONTENTS_FAILED_WARNING;

/// Emits `__rt_phar_read_entry`, `__rt_phar_url_stat` and `__rt_fopen_maybe_phar` for the
/// active target.
pub fn emit_phar_read(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_phar_read_linux_x86_64(emitter);
        return;
    }

    // ===== __rt_phar_read_entry(x0 = url ptr, x1 = url len) -> x0 = fd =====
    emitter.blank();
    emitter.comment("--- runtime: phar_read_entry ---");
    emitter.label_global("__rt_phar_read_entry");
    // Callee-saved layout (survive the file_get_contents / data_stream calls):
    //   x19 = archive buffer ptr   x20 = archive buffer length N
    //   x23 = entry name ptr       x24 = entry name length
    // Frame: [0]x19 [8]x20 [16]x21 [24]x22 [32]x23 [40]x24 [48]x29 [56]x30.
    emitter.instruction("sub sp, sp, #64");                                     // allocate the helper frame
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the helper frame pointer
    emitter.instruction("stp x19, x20, [sp, #0]");                              // save callee-saved x19/x20
    emitter.instruction("stp x21, x22, [sp, #16]");                             // save callee-saved x21/x22
    emitter.instruction("stp x23, x24, [sp, #32]");                             // save callee-saved x23/x24

    // -- bridge reader for native/tar/zip PHAR containers when published --
    abi::emit_symbol_address(emitter, "x9", "_elephc_phar_extract_url_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the optional elephc-phar bridge entry pointer
    emitter.instruction("cbz x9, __rt_phar_read_fail");                         // no authenticating bridge means the PHAR read must fail closed
    abi::emit_symbol_address(emitter, "x2", "_phar_extract_len");
    emitter.instruction("blr x9");                                              // elephc_phar_extract_url(url_ptr, url_len, &len)
    emitter.instruction("cbz x0, __rt_phar_read_fail");                         // bridge miss means archive or entry was not readable
    abi::emit_symbol_address(emitter, "x9", "_phar_extract_len");
    emitter.instruction("ldr x1, [x9]");                                        // load the extracted entry byte length
    emitter.instruction("bl __rt_data_stream");                                 // copy bridge bytes into a readable temp stream
    emitter.instruction("b __rt_phar_read_done");                               // return the bridge-created descriptor
    emitter.label("__rt_phar_read_fail");
    emitter.instruction("mov x0, #-1");                                         // -1 → PHP false (missing archive/entry)
    emitter.label("__rt_phar_read_done");
    emitter.instruction("ldp x19, x20, [sp, #0]");                              // restore callee-saved x19/x20
    emitter.instruction("ldp x21, x22, [sp, #16]");                             // restore callee-saved x21/x22
    emitter.instruction("ldp x23, x24, [sp, #32]");                             // restore callee-saved x23/x24
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the entry stream descriptor

    emit_phar_url_stat_aarch64(emitter);

    // ===== __rt_fopen_maybe_phar(x1=fname ptr, x2=fname len, x3=mode ptr, x4=mode len) =====
    emitter.blank();
    emitter.comment("--- runtime: fopen_maybe_phar ---");
    emitter.label_global("__rt_fopen_maybe_phar");
    // -- compress.zlib://, compress.bzip2:// and reading php://filter opens read the wrapper --
    super::stream_url_contents::emit_fopen_url_hook(emitter);
    // -- php:// URLs (ASCII case-insensitive scheme) go to the php stream opener --
    emitter.instruction("cmp x2, #6");                                          // filename at least "php://" long?
    emitter.instruction("b.lt __rt_fopen_maybe_phar_scheme");                   // too short for php:// — try phar://
    emitter.instruction("ldrb w9, [x1, #0]");                                   // load scheme byte 0
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII letter to lowercase
    emitter.instruction("cmp w9, #0x70");                                       // 'p' or 'P'?
    emitter.instruction("b.ne __rt_fopen_maybe_phar_scheme");                   // not php:// — try phar://
    emitter.instruction("ldrb w9, [x1, #1]");                                   // load scheme byte 1
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII letter to lowercase
    emitter.instruction("cmp w9, #0x68");                                       // 'h' or 'H'?
    emitter.instruction("b.ne __rt_fopen_maybe_phar_scheme");                   // not php:// — try phar://
    emitter.instruction("ldrb w9, [x1, #2]");                                   // load scheme byte 2
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII letter to lowercase
    emitter.instruction("cmp w9, #0x70");                                       // 'p' or 'P'?
    emitter.instruction("b.ne __rt_fopen_maybe_phar_scheme");                   // not php:// — try phar://
    emitter.instruction("ldrb w9, [x1, #3]");                                   // load scheme byte 3
    emitter.instruction("cmp w9, #0x3a");                                       // ':'?
    emitter.instruction("b.ne __rt_fopen_maybe_phar_scheme");                   // not php:// — try phar://
    emitter.instruction("ldrb w9, [x1, #4]");                                   // load scheme byte 4
    emitter.instruction("cmp w9, #0x2f");                                       // '/'?
    emitter.instruction("b.ne __rt_fopen_maybe_phar_scheme");                   // not php:// — try phar://
    emitter.instruction("ldrb w9, [x1, #5]");                                   // load scheme byte 5
    emitter.instruction("cmp w9, #0x2f");                                       // '/'?
    emitter.instruction("b.ne __rt_fopen_maybe_phar_scheme");                   // not php:// — try phar://
    emit_registered_php_wrapper_check_aarch64(emitter);
    emitter.instruction("b __rt_fopen_php_url");                                // tail-call the php:// stream opener (args intact)
    emitter.label("__rt_fopen_maybe_phar_scheme");
    emitter.instruction("cmp x2, #7");                                          // filename at least "phar://" long?
    emitter.instruction("b.lt __rt_fopen_maybe_phar_plain");                    // branch when comparison is below target
    emitter.instruction("ldrb w9, [x1, #0]");                                   // 'p'
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp w9, #0x70");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fopen_maybe_phar_plain");                    // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #1]");                                   // 'h'
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp w9, #0x68");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fopen_maybe_phar_plain");                    // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #2]");                                   // 'a'
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp w9, #0x61");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fopen_maybe_phar_plain");                    // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #3]");                                   // 'r'
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp w9, #0x72");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fopen_maybe_phar_plain");                    // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #4]");                                   // ':'
    emitter.instruction("cmp w9, #0x3a");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fopen_maybe_phar_plain");                    // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #5]");                                   // '/'
    emitter.instruction("cmp w9, #0x2f");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fopen_maybe_phar_plain");                    // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #6]");                                   // '/'
    emitter.instruction("cmp w9, #0x2f");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fopen_maybe_phar_plain");                    // branch when the checked value is nonzero or different
    emitter.instruction("cbz x4, __rt_fopen_maybe_phar_plain");                 // empty mode → not a PHAR wrapper open
    emitter.instruction("ldrb w9, [x3, #0]");                                   // mode[0]
    emitter.instruction("cmp w9, #0x72");                                       // 'r' (read)?
    emitter.instruction("b.eq __rt_fopen_maybe_phar_read");                     // read modes use the runtime PHAR reader
    emitter.instruction("cmp w9, #0x77");                                       // 'w' (write/truncate)?
    emitter.instruction("b.eq __rt_fopen_maybe_phar_write");                    // write modes use the runtime PHAR writer
    emitter.instruction("cmp w9, #0x61");                                       // 'a' (append)?
    emitter.instruction("b.eq __rt_fopen_maybe_phar_write");                    // append modes currently rewrite through the PHAR writer
    emitter.instruction("cmp w9, #0x63");                                       // 'c' (create)?
    emitter.instruction("b.eq __rt_fopen_maybe_phar_write");                    // create modes use the runtime PHAR writer
    emitter.instruction("cmp w9, #0x78");                                       // 'x' (create new)?
    emitter.instruction("b.eq __rt_fopen_maybe_phar_write");                    // exclusive create modes use the runtime PHAR writer
    emitter.instruction("b __rt_fopen_maybe_phar_plain");                       // unsupported PHAR mode falls back to generic open
    emitter.label("__rt_fopen_maybe_phar_read");
    emitter.instruction("mov x0, x1");                                          // url ptr → __rt_phar_read_entry arg0
    emitter.instruction("mov x1, x2");                                          // url len → __rt_phar_read_entry arg1
    emitter.instruction("b __rt_phar_read_entry");                              // tail-call the runtime phar reader
    emitter.label("__rt_fopen_maybe_phar_write");
    emitter.instruction("mov x0, x1");                                          // url ptr → __rt_phar_write_open_url arg0
    emitter.instruction("mov x1, x2");                                          // url len → __rt_phar_write_open_url arg1
    emitter.instruction("b __rt_phar_write_open_url");                          // tail-call the runtime PHAR writer opener
    emitter.label("__rt_fopen_maybe_phar_plain");
    emitter.instruction("b __rt_fopen");                                        // tail-call the generic open (args intact)

    // ===== __rt_file_get_contents_maybe_phar(x1=url ptr, x2=url len) -> x1=str ptr, x2=len =====
    emitter.blank();
    emitter.comment("--- runtime: file_get_contents_maybe_phar ---");
    emitter.label_global("__rt_file_get_contents_maybe_phar");
    emitter.instruction("cmp x2, #7");                                          // at least "phar://" long?
    emitter.instruction("b.lt __rt_fgc_phar_plain");                            // branch when comparison is below target
    emitter.instruction("ldrb w9, [x1, #0]");                                   // 'p'
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp w9, #0x70");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fgc_phar_plain");                            // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #1]");                                   // 'h'
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp w9, #0x68");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fgc_phar_plain");                            // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #2]");                                   // 'a'
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp w9, #0x61");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fgc_phar_plain");                            // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #3]");                                   // 'r'
    emitter.instruction("orr w9, w9, #0x20");                                   // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp w9, #0x72");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fgc_phar_plain");                            // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #4]");                                   // ':'
    emitter.instruction("cmp w9, #0x3a");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fgc_phar_plain");                            // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #5]");                                   // '/'
    emitter.instruction("cmp w9, #0x2f");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fgc_phar_plain");                            // branch when the checked value is nonzero or different
    emitter.instruction("ldrb w9, [x1, #6]");                                   // '/'
    emitter.instruction("cmp w9, #0x2f");                                       // compare runtime values for the next branch
    emitter.instruction("b.ne __rt_fgc_phar_plain");                            // branch when the checked value is nonzero or different
                                                     // phar:// read at run time: open the entry, slurp the fd, close it.
    emitter.instruction("sub sp, sp, #48");                                     // frame: [0]=fd [8]=str ptr [16]=str len [32]=x29 [40]=x30
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("mov x0, x1");                                          // url ptr → __rt_phar_read_entry arg0
    emitter.instruction("mov x1, x2");                                          // url len → __rt_phar_read_entry arg1
    emitter.instruction("bl __rt_phar_read_entry");                             // x0 = entry stream fd (-1 on missing archive/entry)
    emitter.instruction("cmp x0, #0");                                          // did the phar read fail?
    emitter.instruction("b.lt __rt_fgc_phar_fail");                             // → boxed false
    emitter.instruction("str x0, [sp, #0]");                                    // save the fd for the close below
    emitter.instruction("bl __rt_stream_get_contents");                         // (x0=fd) → x1 = string ptr, x2 = length
    emitter.instruction("stp x1, x2, [sp, #8]");                                // save the slurped string ptr/len
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd
    emitter.syscall(6); // close the entry stream fd
    emitter.instruction("ldp x1, x2, [sp, #8]");                                // restore the string ptr/len as the result
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the entry contents string
    emitter.label("__rt_fgc_phar_fail");
    emitter.instruction("mov x1, #0");                                          // null string ptr → file_get_contents boxes false
    emitter.instruction("mov x2, #0");                                          // prepare AArch64 call argument
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the failure (boxed false)
    emitter.label("__rt_fgc_phar_plain");
    // -- a registered user wrapper reaches __rt_fopen so PHP's wrapper setup runs; an XML
    //    class raises the chained context-resource exception there before stream_open.
    emitter.instruction("sub sp, sp, #48");                                     // frame: [0] result ptr, [8] result len, [16] fd, [32] x29/x30
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save the path across the wrapper probe
    emitter.instruction("mov x0, x1");                                          // path ptr → __rt_path_is_wrapper arg0
    emitter.instruction("mov x1, x2");                                          // path len → __rt_path_is_wrapper arg1
    emitter.instruction("bl __rt_path_is_wrapper");                             // does this path name a registered user wrapper?
    emitter.instruction("cbz x0, __rt_fgc_plain_regular");                      // no wrapper: use the ordinary file reader
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // restore the wrapper path
    abi::emit_symbol_address(emitter, "x3", "_meta_mode_r");                   // mode pointer "r"
    emitter.instruction("mov x4, #1");                                          // strlen("r")
    emitter.instruction("bl __rt_fopen");                                       // runs wrapper setup; XML classes throw here
    emitter.instruction("cmp x0, #0");                                          // did the wrapper open fail?
    emitter.instruction("b.lt __rt_fgc_plain_wrapper_fail");                    // failure keeps the previous false result
    emitter.instruction("str x0, [sp, #16]");                                   // save the wrapper fd across the read
    emitter.instruction("bl __rt_stream_get_contents");                         // drain stream_read into an owned string
    emitter.instruction("stp x1, x2, [sp, #0]");                                // save the wrapper contents across the close
    emitter.instruction("ldr x0, [sp, #16]");                                   // reload the wrapper fd
    emitter.instruction("bl __rt_user_wrapper_fclose");                         // run stream_close and free the handle slot
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // restore the wrapper contents as the result
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the wrapper contents
    emitter.label("__rt_fgc_plain_wrapper_fail");
    abi::emit_symbol_address(emitter, "x1", "_diag_file_get_contents_failed_msg"); // pass the failed-open warning text
    emitter.instruction(&format!("mov x2, #{}", FILE_GET_CONTENTS_FAILED_WARNING.len())); // pass the warning byte length
    emitter.instruction("bl __rt_diag_warning");                                // emit or suppress the wrapper open failure warning
    emitter.instruction("mov x1, #0");                                          // null string ptr → file_get_contents boxes false
    emitter.instruction("mov x2, #0");                                          // null string length
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the failure (boxed false)

    emitter.label("__rt_fgc_plain_regular");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // restore the ordinary path
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the helper frame
    emitter.instruction("b __rt_file_get_contents");                            // tail-call the generic reader (args intact)
}

/// Emits `__rt_phar_url_stat(x0 = url ptr, x1 = url len) -> x0`: what php's phar `url_stat`
/// finds at the URL (`0` nothing, `1` an entry, `2` a directory), through the bridge entry a
/// `phar://` read publishes; without it the answer is `0`, as the reader fails closed.
fn emit_phar_url_stat_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: phar_url_stat ---");
    emitter.label_global("__rt_phar_url_stat");
    abi::emit_symbol_address(emitter, "x9", "_elephc_phar_url_stat_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the optional elephc-phar url_stat entry pointer
    emitter.instruction("cbz x9, __rt_phar_url_stat_none");                     // no bridge: nothing is found, as the reader fails closed
    emitter.instruction("br x9");                                               // tail-call elephc_phar_url_stat(url_ptr, url_len)
    emitter.label("__rt_phar_url_stat_none");
    emitter.instruction("mov x0, #0");                                          // answer that nothing is there
    emitter.instruction("ret");                                                 // return to the include-style open
}

/// Emits `__rt_phar_url_stat(rdi = url ptr, rsi = url len) -> rax`, the x86_64 form of
/// [`emit_phar_url_stat_aarch64`].
fn emit_phar_url_stat_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: phar_url_stat ---");
    emitter.label_global("__rt_phar_url_stat");
    abi::emit_load_symbol_to_reg(emitter, "r9", "_elephc_phar_url_stat_fn", 0); // load the optional elephc-phar url_stat entry pointer
    emitter.instruction("test r9, r9");                                         // was the bridge entry published?
    emitter.instruction("jz __rt_phar_url_stat_none_x86");                      // no bridge: nothing is found, as the reader fails closed
    emitter.instruction("jmp r9");                                              // tail-call elephc_phar_url_stat(url_ptr, url_len)
    emitter.label("__rt_phar_url_stat_none_x86");
    emitter.instruction("xor eax, eax");                                        // answer that nothing is there
    emitter.instruction("ret");                                                 // return to the include-style open
}

/// x86_64 Linux variant of the runtime `phar://` read helpers.
fn emit_phar_read_linux_x86_64(emitter: &mut Emitter) {
    // ===== __rt_phar_read_entry(rdi = url ptr, rsi = url len) -> rax = fd =====
    emitter.blank();
    emitter.comment("--- runtime: phar_read_entry ---");
    emitter.label_global("__rt_phar_read_entry");
    // Callee-saved layout (survive the file_get_contents / data_stream calls):
    //   r12 = archive buffer ptr   r13 = archive buffer length N
    //   r14 = entry name ptr       r15 = entry name length
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("push r12");                                            // save callee-saved r12
    emitter.instruction("push r13");                                            // save callee-saved r13
    emitter.instruction("push r14");                                            // save callee-saved r14
    emitter.instruction("push r15");                                            // save callee-saved r15
    emitter.instruction("push rbx");                                            // save callee-saved rbx (data_section)
    emitter.instruction("sub rsp, 8");                                          // realign rsp to 16 (6 pushes left it 8-off) for the nested calls

    // -- bridge reader for native/tar/zip PHAR containers when published --
    abi::emit_load_symbol_to_reg(emitter, "r9", "_elephc_phar_extract_url_fn", 0); // load the optional elephc-phar bridge entry pointer
    emitter.instruction("test r9, r9");                                         // was the bridge reader published?
    emitter.instruction("jz __rt_phar_read_fail_x86");                          // no authenticating bridge means the PHAR read must fail closed
    abi::emit_symbol_address(emitter, "rdx", "_phar_extract_len"); // pass output-length scratch to the bridge
    emitter.instruction("call r9");                                             // elephc_phar_extract_url(url_ptr, url_len, &len)
    emitter.instruction("test rax, rax");                                       // did the bridge find archive bytes?
    emitter.instruction("jz __rt_phar_read_fail_x86");                          // bridge miss means archive or entry was not readable
    emitter.instruction("mov rdi, rax");                                        // pass extracted bytes to data_stream
    abi::emit_load_symbol_to_reg(emitter, "rsi", "_phar_extract_len", 0); // load the extracted entry byte length
    emitter.instruction("call __rt_data_stream");                               // copy bridge bytes into a readable temp stream
    emitter.instruction("jmp __rt_phar_read_done_x86");                         // return the bridge-created descriptor
    emitter.label("__rt_phar_read_fail_x86");
    emitter.instruction("mov rax, -1");                                         // -1 → PHP false
    emitter.label("__rt_phar_read_done_x86");
    emitter.instruction("add rsp, 8");                                          // undo the alignment padding
    emitter.instruction("pop rbx");                                             // restore callee-saved rbx
    emitter.instruction("pop r15");                                             // restore callee-saved r15
    emitter.instruction("pop r14");                                             // restore callee-saved r14
    emitter.instruction("pop r13");                                             // restore callee-saved r13
    emitter.instruction("pop r12");                                             // restore callee-saved r12
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the entry stream descriptor

    emit_phar_url_stat_x86_64(emitter);

    // ===== __rt_fopen_maybe_phar(rax=fname ptr, rdx=fname len, rdi=mode ptr, rsi=mode len) =====
    emitter.blank();
    emitter.comment("--- runtime: fopen_maybe_phar ---");
    emitter.label_global("__rt_fopen_maybe_phar");
    // -- compress.zlib://, compress.bzip2:// and reading php://filter opens read the wrapper --
    super::stream_url_contents::emit_fopen_url_hook(emitter);
    // -- php:// URLs (ASCII case-insensitive scheme) go to the php stream opener --
    emitter.instruction("cmp rdx, 6");                                          // filename at least "php://" long?
    emitter.instruction("jl __rt_fopen_maybe_phar_scheme_x86");                 // too short for php:// — try phar://
    emitter.instruction("movzx r10d, BYTE PTR [rax + 0]");                      // load scheme byte 0
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII letter to lowercase
    emitter.instruction("cmp r10d, 0x70");                                      // 'p' or 'P'?
    emitter.instruction("jne __rt_fopen_maybe_phar_scheme_x86");                // not php:// — try phar://
    emitter.instruction("movzx r10d, BYTE PTR [rax + 1]");                      // load scheme byte 1
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII letter to lowercase
    emitter.instruction("cmp r10d, 0x68");                                      // 'h' or 'H'?
    emitter.instruction("jne __rt_fopen_maybe_phar_scheme_x86");                // not php:// — try phar://
    emitter.instruction("movzx r10d, BYTE PTR [rax + 2]");                      // load scheme byte 2
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII letter to lowercase
    emitter.instruction("cmp r10d, 0x70");                                      // 'p' or 'P'?
    emitter.instruction("jne __rt_fopen_maybe_phar_scheme_x86");                // not php:// — try phar://
    emitter.instruction("cmp BYTE PTR [rax + 3], 0x3a");                        // ':'?
    emitter.instruction("jne __rt_fopen_maybe_phar_scheme_x86");                // not php:// — try phar://
    emitter.instruction("cmp BYTE PTR [rax + 4], 0x2f");                        // '/'?
    emitter.instruction("jne __rt_fopen_maybe_phar_scheme_x86");                // not php:// — try phar://
    emitter.instruction("cmp BYTE PTR [rax + 5], 0x2f");                        // '/'?
    emitter.instruction("jne __rt_fopen_maybe_phar_scheme_x86");                // not php:// — try phar://
    emit_registered_php_wrapper_check_x86_64(emitter);
    emitter.instruction("jmp __rt_fopen_php_url");                              // tail-call the php:// stream opener (args intact)
    emitter.label("__rt_fopen_maybe_phar_scheme_x86");
    emitter.instruction("cmp rdx, 7");                                          // filename at least "phar://" long?
    emitter.instruction("jl __rt_fopen_maybe_phar_plain_x86");                  // branch when comparison is below target
    emitter.instruction("movzx r10d, BYTE PTR [rax + 0]");                      // load URL byte 0
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp r10d, 0x70");                                      // 'p'
    emitter.instruction("jne __rt_fopen_maybe_phar_plain_x86");                 // branch when the checked value is nonzero or different
    emitter.instruction("movzx r10d, BYTE PTR [rax + 1]");                      // load URL byte 1
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp r10d, 0x68");                                      // 'h'
    emitter.instruction("jne __rt_fopen_maybe_phar_plain_x86");                 // branch when the checked value is nonzero or different
    emitter.instruction("movzx r10d, BYTE PTR [rax + 2]");                      // load URL byte 2
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp r10d, 0x61");                                      // 'a'
    emitter.instruction("jne __rt_fopen_maybe_phar_plain_x86");                 // branch when the checked value is nonzero or different
    emitter.instruction("movzx r10d, BYTE PTR [rax + 3]");                      // load URL byte 3
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp r10d, 0x72");                                      // 'r'
    emitter.instruction("jne __rt_fopen_maybe_phar_plain_x86");                 // branch when the checked value is nonzero or different
    emitter.instruction("cmp BYTE PTR [rax + 4], 0x3a");                        // ':'
    emitter.instruction("jne __rt_fopen_maybe_phar_plain_x86");                 // branch when the checked value is nonzero or different
    emitter.instruction("cmp BYTE PTR [rax + 5], 0x2f");                        // '/'
    emitter.instruction("jne __rt_fopen_maybe_phar_plain_x86");                 // branch when the checked value is nonzero or different
    emitter.instruction("cmp BYTE PTR [rax + 6], 0x2f");                        // '/'
    emitter.instruction("jne __rt_fopen_maybe_phar_plain_x86");                 // branch when the checked value is nonzero or different
    emitter.instruction("test rsi, rsi");                                       // empty mode → not a PHAR wrapper open
    emitter.instruction("jz __rt_fopen_maybe_phar_plain_x86");                  // branch when the checked value is zero or equal
    emitter.instruction("cmp BYTE PTR [rdi + 0], 0x72");                        // mode[0] == 'r'?
    emitter.instruction("je __rt_fopen_maybe_phar_read_x86");                   // read modes use the runtime PHAR reader
    emitter.instruction("cmp BYTE PTR [rdi + 0], 0x77");                        // mode[0] == 'w'?
    emitter.instruction("je __rt_fopen_maybe_phar_write_x86");                  // write modes use the runtime PHAR writer
    emitter.instruction("cmp BYTE PTR [rdi + 0], 0x61");                        // mode[0] == 'a'?
    emitter.instruction("je __rt_fopen_maybe_phar_write_x86");                  // append modes currently rewrite through the PHAR writer
    emitter.instruction("cmp BYTE PTR [rdi + 0], 0x63");                        // mode[0] == 'c'?
    emitter.instruction("je __rt_fopen_maybe_phar_write_x86");                  // create modes use the runtime PHAR writer
    emitter.instruction("cmp BYTE PTR [rdi + 0], 0x78");                        // mode[0] == 'x'?
    emitter.instruction("je __rt_fopen_maybe_phar_write_x86");                  // exclusive create modes use the runtime PHAR writer
    emitter.instruction("jmp __rt_fopen_maybe_phar_plain_x86");                 // unsupported PHAR mode falls back to generic open
    emitter.label("__rt_fopen_maybe_phar_read_x86");
    emitter.instruction("mov rdi, rax");                                        // url ptr → __rt_phar_read_entry arg0
    emitter.instruction("mov rsi, rdx");                                        // url len → __rt_phar_read_entry arg1
    emitter.instruction("jmp __rt_phar_read_entry");                            // tail-call the runtime phar reader
    emitter.label("__rt_fopen_maybe_phar_write_x86");
    emitter.instruction("mov rdi, rax");                                        // url ptr → __rt_phar_write_open_url arg0
    emitter.instruction("mov rsi, rdx");                                        // url len → __rt_phar_write_open_url arg1
    emitter.instruction("jmp __rt_phar_write_open_url");                        // tail-call the runtime PHAR writer opener
    emitter.label("__rt_fopen_maybe_phar_plain_x86");
    emitter.instruction("jmp __rt_fopen");                                      // tail-call the generic open (args intact)

    // ===== __rt_file_get_contents_maybe_phar(rax=url ptr, rdx=url len) -> rax=str ptr, rdx=len =====
    emitter.blank();
    emitter.comment("--- runtime: file_get_contents_maybe_phar ---");
    emitter.label_global("__rt_file_get_contents_maybe_phar");
    emitter.instruction("cmp rdx, 7");                                          // at least "phar://" long?
    emitter.instruction("jl __rt_fgc_phar_plain_x86");                          // branch when comparison is below target
    emitter.instruction("movzx r10d, BYTE PTR [rax + 0]");                      // load URL byte 0
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp r10d, 0x70");                                      // 'p'
    emitter.instruction("jne __rt_fgc_phar_plain_x86");                         // branch when the checked value is nonzero or different
    emitter.instruction("movzx r10d, BYTE PTR [rax + 1]");                      // load URL byte 1
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp r10d, 0x68");                                      // 'h'
    emitter.instruction("jne __rt_fgc_phar_plain_x86");                         // branch when the checked value is nonzero or different
    emitter.instruction("movzx r10d, BYTE PTR [rax + 2]");                      // load URL byte 2
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp r10d, 0x61");                                      // 'a'
    emitter.instruction("jne __rt_fgc_phar_plain_x86");                         // branch when the checked value is nonzero or different
    emitter.instruction("movzx r10d, BYTE PTR [rax + 3]");                      // load URL byte 3
    emitter.instruction("or r10d, 0x20");                                       // fold an ASCII scheme letter to lowercase
    emitter.instruction("cmp r10d, 0x72");                                      // 'r'
    emitter.instruction("jne __rt_fgc_phar_plain_x86");                         // branch when the checked value is nonzero or different
    emitter.instruction("cmp BYTE PTR [rax + 4], 0x3a");                        // ':'
    emitter.instruction("jne __rt_fgc_phar_plain_x86");                         // branch when the checked value is nonzero or different
    emitter.instruction("cmp BYTE PTR [rax + 5], 0x2f");                        // '/'
    emitter.instruction("jne __rt_fgc_phar_plain_x86");                         // branch when the checked value is nonzero or different
    emitter.instruction("cmp BYTE PTR [rax + 6], 0x2f");                        // '/'
    emitter.instruction("jne __rt_fgc_phar_plain_x86");                         // branch when the checked value is nonzero or different
                                                        // phar:// read at run time: open the entry, slurp the fd, close it.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // frame: [rbp-8]=fd [rbp-16]=str ptr [rbp-24]=len
    emitter.instruction("mov rdi, rax");                                        // url ptr → __rt_phar_read_entry arg0
    emitter.instruction("mov rsi, rdx");                                        // url len → __rt_phar_read_entry arg1
    emitter.instruction("call __rt_phar_read_entry");                           // rax = entry stream fd (-1 on missing archive/entry)
    emitter.instruction("cmp rax, 0");                                          // did the phar read fail?
    emitter.instruction("jl __rt_fgc_phar_fail_x86");                           // → boxed false
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the fd for the close below
    emitter.instruction("mov rdi, rax");                                        // fd → __rt_stream_get_contents arg
    emitter.instruction("call __rt_stream_get_contents");                       // rax = string ptr, rdx = length
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the slurped string ptr
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the slurped string length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd
    emitter.instruction("call close");                                          // close the entry stream fd
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // restore the string ptr as the result
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // restore the string length as the result
    emitter.instruction("add rsp, 32");                                         // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the entry contents string
    emitter.label("__rt_fgc_phar_fail_x86");
    emitter.instruction("xor eax, eax");                                        // null string ptr → file_get_contents boxes false
    emitter.instruction("xor edx, edx");                                        // clear register value
    emitter.instruction("add rsp, 32");                                         // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the failure (boxed false)
    emitter.label("__rt_fgc_phar_plain_x86");
    // -- a registered user wrapper reaches __rt_fopen so PHP's wrapper setup runs; an XML
    //    class raises the chained context-resource exception there before stream_open.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame base
    emitter.instruction("sub rsp, 32");                                         // frame: [rbp-8] result ptr, [rbp-16] result len, [rbp-24] fd
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the path pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the path length
    emitter.instruction("mov rdi, rax");                                        // path ptr → __rt_path_is_wrapper arg0
    emitter.instruction("mov rsi, rdx");                                        // path len → __rt_path_is_wrapper arg1
    emitter.instruction("call __rt_path_is_wrapper");                           // does this path name a registered user wrapper?
    emitter.instruction("test rax, rax");                                       // no registered wrapper matched?
    emitter.instruction("jz __rt_fgc_plain_regular_x86");                       // use the ordinary file reader
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // restore the wrapper path pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // restore the wrapper path length
    abi::emit_symbol_address(emitter, "rdi", "_meta_mode_r");                   // mode pointer "r"
    emitter.instruction("mov rsi, 1");                                          // strlen("r")
    emitter.instruction("call __rt_fopen");                                     // runs wrapper setup; XML classes throw here
    emitter.instruction("cmp rax, 0");                                          // did the wrapper open fail?
    emitter.instruction("jl __rt_fgc_plain_wrapper_fail_x86");                  // failure keeps the previous false result
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the wrapper fd across the read
    emitter.instruction("mov rdi, rax");                                        // fd → __rt_stream_get_contents
    emitter.instruction("call __rt_stream_get_contents");                       // drain stream_read into an owned string
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the wrapper contents pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save the wrapper contents length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // fd → __rt_user_wrapper_fclose
    emitter.instruction("call __rt_user_wrapper_fclose");                       // run stream_close and free the handle slot
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // restore the wrapper contents pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // restore the wrapper contents length
    emitter.instruction("add rsp, 32");                                         // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the wrapper contents
    emitter.label("__rt_fgc_plain_wrapper_fail_x86");
    abi::emit_symbol_address(emitter, "rdi", "_diag_file_get_contents_failed_msg"); // pass the failed-open warning text
    emitter.instruction(&format!("mov esi, {}", FILE_GET_CONTENTS_FAILED_WARNING.len())); // pass the warning byte length
    emitter.instruction("call __rt_diag_warning");                              // emit or suppress the wrapper open failure warning
    emitter.instruction("xor eax, eax");                                        // null string pointer → file_get_contents boxes false
    emitter.instruction("xor edx, edx");                                        // null string length
    emitter.instruction("add rsp, 32");                                         // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the failure (boxed false)

    emitter.label("__rt_fgc_plain_regular_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // restore the ordinary path pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // restore the ordinary path length
    emitter.instruction("add rsp, 32");                                         // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_file_get_contents");                          // tail-call the generic reader (args intact)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    /// Verifies every supported architecture emits only the authenticating bridge path.
    #[test]
    fn missing_phar_bridge_never_enters_the_assembly_parser() {
        for (target, fail_branch, legacy_branch) in [
            (
                Target::new(Platform::MacOS, Arch::AArch64),
                "cbz x9, __rt_phar_read_fail",
                "cbz x9, __rt_phar_read_asm_fallback",
            ),
            (
                Target::new(Platform::Linux, Arch::X86_64),
                "jz __rt_phar_read_fail_x86",
                "jz __rt_phar_read_asm_fallback_x86",
            ),
        ] {
            let mut emitter = Emitter::new(target);
            emit_phar_read(&mut emitter);
            let assembly = emitter.output();
            assert!(assembly.contains(fail_branch), "{target:?}");
            assert!(!assembly.contains(legacy_branch), "{target:?}");
            assert!(!assembly.contains("__rt_phar_read_asm_fallback:"), "{target:?}");
            assert!(!assembly.contains("__rt_phar_read_asm_fallback_x86:"), "{target:?}");
            assert!(!assembly.contains("__rt_phar_inflate_raw:"), "{target:?}");
            assert!(!assembly.contains("__rt_phar_bzip2_decompress:"), "{target:?}");
        }
    }
}

/// Sends a `php://` URL to `__rt_fopen` when PHP code registered its own `php` wrapper.
///
/// `stream_wrapper_register('php', ...)` (after unregistering the built-in one) replaces the
/// built-in streams in PHP, so the user wrapper's `stream_open()` must see the URL. `__rt_fopen`
/// already scans `_user_wrappers`; this scan only decides whether to skip the built-in opener.
/// Uses x9-x15 and keeps the x1-x4 arguments intact.
fn emit_registered_php_wrapper_check_aarch64(emitter: &mut Emitter) {
    abi::emit_symbol_address(emitter, "x10", "_user_wrappers");
    emitter.instruction("mov x11, #0");                                         // wrapper slot index
    emitter.label("__rt_fopen_maybe_phar_php_uw_slot");
    emitter.instruction("cmp x11, #64");                                        // checked every wrapper slot (USER_WRAPPER_REGISTRATIONS_CAP)?
    emitter.instruction("b.ge __rt_fopen_maybe_phar_php_builtin");              // no user wrapper for php: use the built-in streams
    emitter.instruction("add x12, x10, x11, lsl #5");                           // slot base = table + index * 32
    emitter.instruction("ldr x13, [x12]");                                      // stored protocol pointer
    emitter.instruction("cbz x13, __rt_fopen_maybe_phar_php_uw_next");          // empty slot: skip it
    emitter.instruction("ldr x14, [x12, #8]");                                  // stored protocol length
    emitter.instruction("cmp x14, #3");                                         // is it three bytes long, like "php"?
    emitter.instruction("b.ne __rt_fopen_maybe_phar_php_uw_next");              // no: another protocol
    for (index, byte) in [(0, "0x70"), (1, "0x68"), (2, "0x70")] {
        emitter.instruction(&format!("ldrb w15, [x13, #{index}]"));             // stored protocol byte
        emitter.instruction("orr w15, w15, #0x20");                             // fold an ASCII letter to lowercase
        emitter.instruction(&format!("cmp w15, #{byte}"));                      // does it spell "php"?
        emitter.instruction("b.ne __rt_fopen_maybe_phar_php_uw_next");          // no: another protocol
    }
    emitter.instruction("b __rt_fopen_maybe_phar_plain");                       // a user php wrapper: let __rt_fopen dispatch to it
    emitter.label("__rt_fopen_maybe_phar_php_uw_next");
    emitter.instruction("add x11, x11, #1");                                    // next wrapper slot
    emitter.instruction("b __rt_fopen_maybe_phar_php_uw_slot");                 // keep scanning the registrations
    emitter.label("__rt_fopen_maybe_phar_php_builtin");
}

/// x86_64 twin of [`emit_registered_php_wrapper_check_aarch64`]: uses rcx and r8-r11 and keeps
/// the rax/rdx/rdi/rsi arguments intact.
fn emit_registered_php_wrapper_check_x86_64(emitter: &mut Emitter) {
    abi::emit_symbol_address(emitter, "r8", "_user_wrappers");
    emitter.instruction("xor r9d, r9d");                                        // wrapper slot index
    emitter.label("__rt_fopen_maybe_phar_php_uw_slot_x86");
    emitter.instruction("cmp r9, 64");                                          // checked every wrapper slot (USER_WRAPPER_REGISTRATIONS_CAP)?
    emitter.instruction("jge __rt_fopen_maybe_phar_php_builtin_x86");           // no user wrapper for php: use the built-in streams
    emitter.instruction("mov r10, r9");                                         // copy the slot index for scaling
    emitter.instruction("shl r10, 5");                                          // slot offset = index * 32
    emitter.instruction("add r10, r8");                                         // slot base = table + offset
    emitter.instruction("mov r11, QWORD PTR [r10]");                            // stored protocol pointer
    emitter.instruction("test r11, r11");                                       // is this slot empty?
    emitter.instruction("jz __rt_fopen_maybe_phar_php_uw_next_x86");            // empty slot: skip it
    emitter.instruction("cmp QWORD PTR [r10 + 8], 3");                          // is it three bytes long, like "php"?
    emitter.instruction("jne __rt_fopen_maybe_phar_php_uw_next_x86");           // no: another protocol
    for (index, byte) in [(0, "0x70"), (1, "0x68"), (2, "0x70")] {
        emitter.instruction(&format!("movzx ecx, BYTE PTR [r11 + {index}]"));   // stored protocol byte
        emitter.instruction("or ecx, 0x20");                                    // fold an ASCII letter to lowercase
        emitter.instruction(&format!("cmp ecx, {byte}"));                       // does it spell "php"?
        emitter.instruction("jne __rt_fopen_maybe_phar_php_uw_next_x86");       // no: another protocol
    }
    emitter.instruction("jmp __rt_fopen_maybe_phar_plain_x86");                 // a user php wrapper: let __rt_fopen dispatch to it
    emitter.label("__rt_fopen_maybe_phar_php_uw_next_x86");
    emitter.instruction("add r9, 1");                                           // next wrapper slot
    emitter.instruction("jmp __rt_fopen_maybe_phar_php_uw_slot_x86");           // keep scanning the registrations
    emitter.label("__rt_fopen_maybe_phar_php_builtin_x86");
}
