//! Purpose:
//! Emits the RFC 2397 `data:` URI reader shared by `fopen()` and `file_get_contents()`:
//! `__rt_data_uri_decode`, `__rt_data_uri_open`, `__rt_data_uri_read` and `__rt_data_uri_fail`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - `__rt_fopen` and `__rt_file_get_contents_maybe_url` when the path starts with `data:`.
//!
//! Key details:
//! - The parser is php-src's `php_stream_url_wrap_rfc2397` (main/streams/memory.c): an optional `//`
//!   after `data:`, a media type, `;name=value` parameters, an optional trailing `;base64`, a comma,
//!   then the payload (urldecode, or strict base64).
//! - A malformed URL fails with php's `rfc2397: ...` reason through the shared `__rt_open_failed`.
//! - The decoded payload backs a read/write temp-file stream for `fopen()` (`__rt_data_stream`),
//!   or is persisted as an owned string for `file_get_contents()`.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// The `(symbol, text)` reasons `__rt_data_uri_decode` reports, indexed from 1 by its error code.
/// Each text is emitted with a trailing newline, as `__rt_diag_warning` expects.
pub(crate) const DATA_URI_REASONS: [(&str, &str); 7] = [
    ("_diag_rfc2397_no_comma", "rfc2397: no comma in URL"),
    ("_diag_rfc2397_media", "rfc2397: illegal media type"),
    ("_diag_rfc2397_param", "rfc2397: illegal parameter"),
    ("_diag_rfc2397_decode", "rfc2397: unable to decode"),
    ("_diag_rfc2397_url", "rfc2397: illegal URL"),
    // Code 6: the scheme matched case-insensitively ("Data:") but the wrapper wants lowercase.
    ("_diag_rfc2397_op", "operation failed"),
    // Code 7: "Data:,x" is no wrapper URL at all, so php opens it as a file that does not exist.
    ("_diag_rfc2397_noent", "No such file or directory"),
];

/// Emits every `data:` URI helper for the active target.
pub fn emit_data_uri(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
    } else {
        emit_aarch64(emitter);
    }
}

fn emit_aarch64(emitter: &mut Emitter) {
    // ---- __rt_data_uri_decode: x1/x2 = "data:..." URL -> x0 = 0 ok (x1/x2 = payload) or error code ----
    emitter.blank();
    emitter.comment("--- runtime: data_uri_decode ---");
    emitter.label_global("__rt_data_uri_decode");
    emitter.instruction("sub sp, sp, #16");                                     // frame for the decoder calls
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("ldrb w9, [x1]");                                       // the scheme's first letter
    emitter.instruction("cmp w9, #100");                                        // php-src matches the scheme case-insensitively but then needs a lowercase "data:"
    emitter.instruction("b.eq __rt_data_uri_lower");                            // lowercase
    emitter.instruction("mov x0, #7");                                          // without "//" php-src never routes it to the wrapper: a plain missing file
    emitter.instruction("cmp x2, #7");                                          // room for "data://"?
    emitter.instruction("b.lt __rt_data_uri_ret");                              // no
    emitter.instruction("ldrb w9, [x1, #5]");                                   // first byte after the colon
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_data_uri_ret");                              // no
    emitter.instruction("ldrb w9, [x1, #6]");                                   // second byte after the colon
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_data_uri_ret");                              // no
    emitter.instruction("mov x0, #6");                                          // "Data://": the wrapper is found but refuses the spelling: "operation failed"
    emitter.instruction("b __rt_data_uri_ret");                                 // return
    emitter.label("__rt_data_uri_lower");
    emitter.instruction("add x1, x1, #5");                                      // skip "data:"
    emitter.instruction("sub x2, x2, #5");                                      // remaining length
    emitter.instruction("cmp x2, #2");                                          // room for a "//" authority marker?
    emitter.instruction("b.lt __rt_data_uri_nostrip");                          // no
    emitter.instruction("ldrb w9, [x1, #0]");                                   // first byte
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_data_uri_nostrip");                          // no
    emitter.instruction("ldrb w9, [x1, #1]");                                   // second byte
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_data_uri_nostrip");                          // no
    emitter.instruction("add x1, x1, #2");                                      // skip "//"
    emitter.instruction("sub x2, x2, #2");                                      // remaining length
    emitter.label("__rt_data_uri_nostrip");
    emitter.instruction("mov x3, #0");                                          // comma index
    emitter.label("__rt_data_uri_comma");
    emitter.instruction("cmp x3, x2");                                          // ran out of bytes?
    emitter.instruction("b.ge __rt_data_uri_err1");                             // no comma in URL
    emitter.instruction("ldrb w9, [x1, x3]");                                   // candidate byte
    emitter.instruction("cmp w9, #44");                                         // ','?
    emitter.instruction("b.eq __rt_data_uri_have_comma");                       // found
    emitter.instruction("add x3, x3, #1");                                      // next byte
    emitter.instruction("b __rt_data_uri_comma");                               // keep scanning
    emitter.label("__rt_data_uri_have_comma");
    emitter.instruction("mov x10, #0");                                         // base64 flag
    emitter.instruction("cbz x3, __rt_data_uri_data");                          // empty meta: plain data
    emitter.instruction("mov x4, #-1");                                         // first ';' in the meta (-1: none)
    emitter.instruction("mov x5, #-1");                                         // first '/' in the meta (-1: none)
    emitter.instruction("mov x6, #0");                                          // scan index
    emitter.label("__rt_data_uri_scan");
    emitter.instruction("cmp x6, x3");                                          // scanned the whole meta?
    emitter.instruction("b.ge __rt_data_uri_scanned");                          // yes
    emitter.instruction("ldrb w9, [x1, x6]");                                   // meta byte
    emitter.instruction("cmp w9, #59");                                         // ';'?
    emitter.instruction("b.ne __rt_data_uri_scan_slash");                       // no
    emitter.instruction("cmn x4, #1");                                          // still unset?
    emitter.instruction("b.ne __rt_data_uri_scan_slash");                       // already seen
    emitter.instruction("mov x4, x6");                                          // remember the first ';'
    emitter.label("__rt_data_uri_scan_slash");
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_data_uri_scan_next");                        // no
    emitter.instruction("cmn x5, #1");                                          // still unset?
    emitter.instruction("b.ne __rt_data_uri_scan_next");                        // already seen
    emitter.instruction("mov x5, x6");                                          // remember the first '/'
    emitter.label("__rt_data_uri_scan_next");
    emitter.instruction("add x6, x6, #1");                                      // next byte
    emitter.instruction("b __rt_data_uri_scan");                                // keep scanning
    emitter.label("__rt_data_uri_scanned");
    emitter.instruction("cmn x4, #1");                                          // any ';'?
    emitter.instruction("b.ne __rt_data_uri_have_meta");                        // yes
    emitter.instruction("cmn x5, #1");                                          // any '/'?
    emitter.instruction("b.eq __rt_data_uri_err2");                             // neither: illegal media type
    emitter.label("__rt_data_uri_have_meta");
    emitter.instruction("cmn x5, #1");                                          // no '/': the meta can only be ";base64"
    emitter.instruction("b.eq __rt_data_uri_only_base64");                      // check that
    emitter.instruction("cmn x4, #1");                                          // no ';': the media type is the whole meta
    emitter.instruction("b.eq __rt_data_uri_media");                            // take it
    emitter.instruction("cmp x5, x4");                                          // '/' before the first ';'?
    emitter.instruction("b.lt __rt_data_uri_media");                            // yes: a media type then parameters
    emitter.label("__rt_data_uri_only_base64");
    emitter.instruction("cbnz x4, __rt_data_uri_err2");                         // must start with ';'
    emitter.instruction("cmp x3, #7");                                          // exactly ";base64"?
    emitter.instruction("b.ne __rt_data_uri_err2");                             // no
    emitter.instruction("ldr x9, [x1]");                                        // ";base64," (the comma is the eighth byte)
    abi::emit_load_int_immediate(emitter, "x11", i64::from_le_bytes(*b";base64,"));
    emitter.instruction("cmp x9, x11");                                         // matches?
    emitter.instruction("b.ne __rt_data_uri_err2");                             // no
    emitter.instruction("mov x10, #1");                                         // base64 payload
    emitter.instruction("b __rt_data_uri_data");                                // decode it
    emitter.label("__rt_data_uri_media");
    emitter.instruction("cmn x4, #1");                                          // a ';' after the media type?
    emitter.instruction("csel x7, x3, x4, eq");                                 // q = end of the media type (the ';' or the meta end)
    emitter.instruction("sub x8, x3, x7");                                      // m = meta bytes left
    emitter.label("__rt_data_uri_params");
    emitter.instruction("cbz x8, __rt_data_uri_params_done");                   // nothing left
    emitter.instruction("ldrb w9, [x1, x7]");                                   // next byte
    emitter.instruction("cmp w9, #59");                                         // ';' starts a parameter
    emitter.instruction("b.ne __rt_data_uri_params_done");                      // no
    emitter.instruction("add x7, x7, #1");                                      // skip the ';'
    emitter.instruction("sub x8, x8, #1");                                      // one byte less
    emitter.instruction("mov x11, #-1");                                        // first '=' in the parameter (-1: none)
    emitter.instruction("mov x12, #-1");                                        // first ';' in the parameter (-1: none)
    emitter.instruction("mov x13, #0");                                         // scan index
    emitter.label("__rt_data_uri_pscan");
    emitter.instruction("cmp x13, x8");                                         // scanned what is left?
    emitter.instruction("b.ge __rt_data_uri_pscanned");                         // yes
    emitter.instruction("add x14, x7, x13");                                    // absolute index
    emitter.instruction("ldrb w9, [x1, x14]");                                  // byte
    emitter.instruction("cmp w9, #61");                                         // '='?
    emitter.instruction("b.ne __rt_data_uri_pscan_semi");                       // no
    emitter.instruction("cmn x11, #1");                                         // still unset?
    emitter.instruction("b.ne __rt_data_uri_pscan_semi");                       // already seen
    emitter.instruction("mov x11, x13");                                        // remember the first '='
    emitter.label("__rt_data_uri_pscan_semi");
    emitter.instruction("cmp w9, #59");                                         // ';'?
    emitter.instruction("b.ne __rt_data_uri_pscan_next");                       // no
    emitter.instruction("cmn x12, #1");                                         // still unset?
    emitter.instruction("b.ne __rt_data_uri_pscan_next");                       // already seen
    emitter.instruction("mov x12, x13");                                        // remember the first ';'
    emitter.label("__rt_data_uri_pscan_next");
    emitter.instruction("add x13, x13, #1");                                    // next byte
    emitter.instruction("b __rt_data_uri_pscan");                               // keep scanning
    emitter.label("__rt_data_uri_pscanned");
    emitter.instruction("cmn x11, #1");                                         // no '=': it can only be "base64"
    emitter.instruction("b.eq __rt_data_uri_pbase");                            // check that
    emitter.instruction("cmn x12, #1");                                         // no ';' after the '=': a name=value pair
    emitter.instruction("b.eq __rt_data_uri_pparam");                           // take it
    emitter.instruction("cmp x12, x11");                                        // ';' before '='?
    emitter.instruction("b.lt __rt_data_uri_pbase");                            // yes: it can only be "base64"
    emitter.label("__rt_data_uri_pparam");
    emitter.instruction("cmn x12, #1");                                         // the pair ends at the next ';' or the meta end
    emitter.instruction("csel x9, x8, x12, eq");                                // bytes the pair spans
    emitter.instruction("add x7, x7, x9");                                      // consume it
    emitter.instruction("sub x8, x8, x9");                                      // consume it
    emitter.instruction("b __rt_data_uri_params");                              // next parameter
    emitter.label("__rt_data_uri_pbase");
    emitter.instruction("cmp x8, #6");                                          // exactly "base64" left?
    emitter.instruction("b.ne __rt_data_uri_err3");                             // no: illegal parameter
    emitter.instruction("add x14, x1, x7");                                     // the six bytes
    emitter.instruction("ldr w9, [x14]");                                       // "base"
    emitter.instruction("mov w11, #0x6162");                                    // "ba" ...
    emitter.instruction("movk w11, #0x6573, lsl #16");                          // ... "base"
    emitter.instruction("cmp w9, w11");                                         // matches?
    emitter.instruction("b.ne __rt_data_uri_err3");                             // no
    emitter.instruction("ldrh w9, [x14, #4]");                                  // "64"
    emitter.instruction("mov w11, #0x3436");                                    // "64"
    emitter.instruction("cmp w9, w11");                                         // matches?
    emitter.instruction("b.ne __rt_data_uri_err3");                             // no
    emitter.instruction("mov x10, #1");                                         // base64 payload
    emitter.instruction("add x7, x7, #6");                                      // consume "base64"
    emitter.instruction("sub x8, x8, #6");                                      // consume "base64"
    emitter.label("__rt_data_uri_params_done");
    emitter.instruction("cbnz x8, __rt_data_uri_err5");                         // bytes left over: illegal URL
    emitter.label("__rt_data_uri_data");
    emitter.instruction("add x1, x1, x3");                                      // skip the meta
    emitter.instruction("add x1, x1, #1");                                      // skip the comma
    emitter.instruction("sub x2, x2, x3");                                      // payload length
    emitter.instruction("sub x2, x2, #1");                                      // payload length
    emitter.instruction("cbnz x10, __rt_data_uri_b64");                         // base64 payload
    emitter.instruction("bl __rt_urldecode");                                   // php_url_decode: '+' and %XX
    emitter.instruction("mov x0, #0");                                          // success
    emitter.instruction("b __rt_data_uri_ret");                                 // return
    emitter.label("__rt_data_uri_b64");
    emitter.instruction("mov x3, #1");                                          // strict decoding
    emitter.instruction("bl __rt_base64_decode");                               // x0 = 1 ok, x1/x2 = payload
    emitter.instruction("cbz x0, __rt_data_uri_err4");                          // undecodable payload
    emitter.instruction("mov x0, #0");                                          // success
    emitter.instruction("b __rt_data_uri_ret");                                 // return
    for code in 1..=5 {
        emitter.label(&format!("__rt_data_uri_err{}", code));
        emitter.instruction(&format!("mov x0, #{}", code));                     // error code
        emitter.instruction("b __rt_data_uri_ret");                             // return
    }
    emitter.label("__rt_data_uri_ret");
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the frame
    emitter.instruction("ret");                                                 // x0 = status

    // ---- __rt_data_uri_fail: x0 = error code, x1/x2 = URL: emits php's warning ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_fail");
    for (i, (symbol, text)) in DATA_URI_REASONS.iter().enumerate() {
        emitter.instruction(&format!("cmp x0, #{}", i + 1));                    // is it this error?
        emitter.instruction(&format!("b.ne __rt_data_uri_fail_next{}", i));     // no
        abi::emit_symbol_address(emitter, "x3", symbol);
        emitter.instruction(&format!("mov x4, #{}", text.len() + 1));           // reason length with the newline
        emitter.instruction("b __rt_open_failed");                              // report through the shared formatter
        emitter.label(&format!("__rt_data_uri_fail_next{}", i));
    }
    emitter.instruction("b __rt_open_failed");                                  // unreachable: every code is listed (x3/x4 stay as the caller left them)

    // ---- __rt_data_uri_open: x1/x2 = URL -> x0 = fd or -1 (warned) ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_open");
    emitter.instruction("sub sp, sp, #48");                                     // frame for the URL, the descriptor and the calls
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("stp x1, x2, [sp, #0]");                                // keep the URL for the warning
    emitter.instruction("bl __rt_data_uri_decode");                             // parse and decode
    emitter.instruction("cbnz x0, __rt_data_uri_open_fail");                    // malformed
    emitter.instruction("mov x0, x1");                                          // payload pointer
    emitter.instruction("mov x1, x2");                                          // payload length
    emitter.instruction("bl __rt_data_stream");                                 // back it with a readable stream
    emitter.instruction("cmp x0, #0");                                          // did the stream open?
    emitter.instruction("b.lt __rt_data_uri_open_ret");                         // no: nothing was allocated
    emitter.instruction("mov x9, #1");                                          // php's data: wrapper opens a hidden inner stream right after the outer one
    abi::emit_store_reg_to_symbol(emitter, "x9", "_resource_id_skip", 0);       // the next minted id is followed by one skipped id
    emitter.instruction("str x0, [sp, #32]");                                   // keep the descriptor
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // the URL
    emitter.instruction("bl __rt_str_persist");                                 // own a copy: stream_get_meta_data() reports and parses it
    emitter.instruction("ldr x0, [sp, #32]");                                   // the descriptor
    emitter.instruction("cmp x0, #256");                                        // the URL table covers 256 descriptors
    emitter.instruction("b.hs __rt_data_uri_open_ret");                         // higher ones report no data: metadata
    abi::emit_symbol_address(emitter, "x9", "_data_uri_urls");
    emitter.instruction("add x9, x9, x0, lsl #4");                              // entry = base + fd * 16
    emitter.instruction("stp x1, x2, [x9]");                                    // remember the URL for this descriptor
    emitter.instruction("b __rt_data_uri_open_ret");                            // return the descriptor
    emitter.label("__rt_data_uri_open_fail");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // the URL
    emitter.instruction("bl __rt_data_uri_fail");                               // "fopen(<url>): Failed to open stream: rfc2397: ..."
    emitter.instruction("mov x0, #-1");                                         // failure
    emitter.label("__rt_data_uri_open_ret");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // x0 = fd or -1

    // ---- __rt_data_uri_read: x1/x2 = URL -> x1/x2 = owned payload, or null (warned) ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_read");
    emitter.instruction("sub sp, sp, #32");                                     // frame for the URL and the calls
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("stp x1, x2, [sp, #0]");                                // keep the URL for the warning
    emitter.instruction("bl __rt_data_uri_decode");                             // parse and decode
    emitter.instruction("cbnz x0, __rt_data_uri_read_fail");                    // malformed
    emitter.instruction("bl __rt_str_persist");                                 // own the payload before the scratch is reused
    emitter.instruction("b __rt_data_uri_read_ret");                            // return it
    emitter.label("__rt_data_uri_read_fail");
    abi::emit_load_symbol_to_reg(emitter, "x11", "_wrapper_open_fn", 0);
    emitter.instruction("cbnz x11, __rt_data_uri_read_named");                  // the caller (file()) already named itself
    emitter.instruction("mov x9, #1");                                          // name file_get_contents() in the warning
    abi::emit_store_reg_to_symbol(emitter, "x9", "_wrapper_open_fn", 0);
    emitter.label("__rt_data_uri_read_named");
    emitter.instruction("ldp x1, x2, [sp, #0]");                                // the URL
    emitter.instruction("bl __rt_data_uri_fail");                               // "<function>(<url>): Failed to open stream: rfc2397: ..."
    abi::emit_load_symbol_to_reg(emitter, "x11", "_wrapper_open_fn", 0);
    emitter.instruction("cmp x11, #1");                                         // did this routine name file_get_contents()?
    emitter.instruction("b.ne __rt_data_uri_read_nulled");                      // no: the caller resets its own name
    emitter.instruction("mov x9, #0");                                          // back to the fopen() wording for the next opener
    abi::emit_store_reg_to_symbol(emitter, "x9", "_wrapper_open_fn", 0);
    emitter.label("__rt_data_uri_read_nulled");
    emitter.instruction("mov x1, #0");                                          // null string pointer: PHP false
    emitter.instruction("mov x2, #0");                                          // zero length
    emitter.label("__rt_data_uri_read_ret");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("ret");                                                 // x1/x2 = payload

    // ---- __rt_file_read_payload: x1/x2 = path -> x1/x2 = owned payload (file() and readers) ----
    emitter.blank();
    emitter.label_global("__rt_file_read_payload");
    emitter.instruction("cmp x2, #5");                                          // room for "data:"?
    emitter.instruction("b.lt __rt_file_read_plain");                           // no
    emitter.instruction("ldr w9, [x1]");                                        // first four path bytes
    emitter.instruction("orr w9, w9, #0x20202020");                             // scheme names compare case-insensitively
    abi::emit_load_int_immediate(emitter, "x10", i64::from_le_bytes(*b"data\0\0\0\0"));
    emitter.instruction("cmp w9, w10");                                         // "data"?
    emitter.instruction("b.ne __rt_file_read_plain");                           // no
    emitter.instruction("ldrb w9, [x1, #4]");                                   // fifth byte
    emitter.instruction("cmp w9, #58");                                         // ':'?
    emitter.instruction("b.ne __rt_file_read_plain");                           // no
    emitter.instruction("b __rt_data_uri_read");                                // tail-call the data: reader
    emitter.label("__rt_file_read_plain");
    emitter.instruction("b __rt_file_get_contents");                            // an ordinary path

    // ---- __rt_readfile_data: x1/x2 = "data:" URL -> x0 = bytes written, or -2 (warned) ----
    emitter.blank();
    emitter.label_global("__rt_readfile_data");
    emitter.instruction("sub sp, sp, #32");                                     // frame for the payload and the calls
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("mov x9, #3");                                          // name readfile() in a malformed-URL warning
    abi::emit_store_reg_to_symbol(emitter, "x9", "_wrapper_open_fn", 0);
    emitter.instruction("bl __rt_data_uri_read");                               // decode: x1/x2 = owned payload, or null (warned)
    emitter.instruction("mov x9, #0");                                          // back to the fopen() wording for the next opener
    abi::emit_store_reg_to_symbol(emitter, "x9", "_wrapper_open_fn", 0);
    emitter.instruction("cbz x1, __rt_readfile_data_fail");                     // malformed URL: PHP false
    emitter.instruction("stp x1, x2, [sp, #0]");                                // keep the payload for the release and the count
    emitter.instruction("bl __rt_vd_write");                                    // write it through the ob/web-aware stdout sink
    emitter.instruction("ldr x0, [sp, #0]");                                    // the payload block
    emitter.instruction("bl __rt_heap_free_safe");                              // release it
    emitter.instruction("ldr x0, [sp, #8]");                                    // bytes written
    emitter.instruction("b __rt_readfile_data_ret");                            // return the count
    emitter.label("__rt_readfile_data_fail");
    emitter.instruction("mov x0, #-2");                                         // open failure sentinel for PHP false
    emitter.label("__rt_readfile_data_ret");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("ret");                                                 // x0 = result
}

fn emit_x86_64(emitter: &mut Emitter) {
    // Frame slots of __rt_data_uri_decode.
    const P: &str = "QWORD PTR [rbp - 8]";
    const N: &str = "QWORD PTR [rbp - 16]";
    const C: &str = "QWORD PTR [rbp - 24]";
    const FLAG: &str = "QWORD PTR [rbp - 32]";
    const Q: &str = "QWORD PTR [rbp - 40]";
    const M: &str = "QWORD PTR [rbp - 48]";

    // ---- __rt_data_uri_decode: rax/rdx = "data:..." URL -> r8 = 0 ok (rax/rdx = payload) or error code ----
    emitter.blank();
    emitter.comment("--- runtime: data_uri_decode ---");
    emitter.label_global("__rt_data_uri_decode");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame base
    emitter.instruction("sub rsp, 64");                                         // spill slots for the cursor state
    emitter.instruction("cmp BYTE PTR [rax], 100");                             // php-src matches the scheme case-insensitively but then needs a lowercase "data:"
    emitter.instruction("je __rt_data_uri_lower");                              // lowercase
    emitter.instruction("mov r8d, 7");                                          // without "//" php-src never routes it to the wrapper: a plain missing file
    emitter.instruction("cmp rdx, 7");                                          // room for "data://"?
    emitter.instruction("jl __rt_data_uri_ret");                                // no
    emitter.instruction("cmp WORD PTR [rax + 5], 0x2f2f");                      // "//" after the colon?
    emitter.instruction("jne __rt_data_uri_ret");                               // no
    emitter.instruction("mov r8d, 6");                                          // "Data://": the wrapper is found but refuses the spelling: "operation failed"
    emitter.instruction("jmp __rt_data_uri_ret");                               // return
    emitter.label("__rt_data_uri_lower");
    emitter.instruction("lea r9, [rax + 5]");                                   // skip "data:"
    emitter.instruction("lea r10, [rdx - 5]");                                  // remaining length
    emitter.instruction("cmp r10, 2");                                          // room for a "//" authority marker?
    emitter.instruction("jl __rt_data_uri_nostrip");                            // no
    emitter.instruction("cmp BYTE PTR [r9], 47");                               // '/'?
    emitter.instruction("jne __rt_data_uri_nostrip");                           // no
    emitter.instruction("cmp BYTE PTR [r9 + 1], 47");                           // '/'?
    emitter.instruction("jne __rt_data_uri_nostrip");                           // no
    emitter.instruction("add r9, 2");                                           // skip "//"
    emitter.instruction("sub r10, 2");                                          // remaining length
    emitter.label("__rt_data_uri_nostrip");
    emitter.instruction("xor ecx, ecx");                                        // comma index
    emitter.label("__rt_data_uri_comma");
    emitter.instruction("cmp rcx, r10");                                        // ran out of bytes?
    emitter.instruction("jge __rt_data_uri_err1");                              // no comma in URL
    emitter.instruction("cmp BYTE PTR [r9 + rcx], 44");                         // ','?
    emitter.instruction("je __rt_data_uri_have_comma");                         // found
    emitter.instruction("add rcx, 1");                                          // next byte
    emitter.instruction("jmp __rt_data_uri_comma");                             // keep scanning
    emitter.label("__rt_data_uri_have_comma");
    emitter.instruction(&format!("mov {}, r9", P));                             // keep the payload cursor
    emitter.instruction(&format!("mov {}, r10", N));                            // keep the remaining length
    emitter.instruction(&format!("mov {}, rcx", C));                            // keep the meta length
    emitter.instruction(&format!("mov {}, 0", FLAG));                           // base64 flag
    emitter.instruction("test rcx, rcx");                                       // empty meta?
    emitter.instruction("jz __rt_data_uri_data");                               // plain data
    emitter.instruction("mov rsi, -1");                                         // first ';' in the meta (-1: none)
    emitter.instruction("mov rdi, -1");                                         // first '/' in the meta (-1: none)
    emitter.instruction("xor r8d, r8d");                                        // scan index
    emitter.label("__rt_data_uri_scan");
    emitter.instruction("cmp r8, rcx");                                         // scanned the whole meta?
    emitter.instruction("jge __rt_data_uri_scanned");                           // yes
    emitter.instruction("movzx eax, BYTE PTR [r9 + r8]");                       // meta byte
    emitter.instruction("cmp al, 59");                                          // ';'?
    emitter.instruction("jne __rt_data_uri_scan_slash");                        // no
    emitter.instruction("cmp rsi, -1");                                         // still unset?
    emitter.instruction("jne __rt_data_uri_scan_slash");                        // already seen
    emitter.instruction("mov rsi, r8");                                         // remember the first ';'
    emitter.label("__rt_data_uri_scan_slash");
    emitter.instruction("cmp al, 47");                                          // '/'?
    emitter.instruction("jne __rt_data_uri_scan_next");                         // no
    emitter.instruction("cmp rdi, -1");                                         // still unset?
    emitter.instruction("jne __rt_data_uri_scan_next");                         // already seen
    emitter.instruction("mov rdi, r8");                                         // remember the first '/'
    emitter.label("__rt_data_uri_scan_next");
    emitter.instruction("add r8, 1");                                           // next byte
    emitter.instruction("jmp __rt_data_uri_scan");                              // keep scanning
    emitter.label("__rt_data_uri_scanned");
    emitter.instruction("cmp rsi, -1");                                         // any ';'?
    emitter.instruction("jne __rt_data_uri_have_meta");                         // yes
    emitter.instruction("cmp rdi, -1");                                         // any '/'?
    emitter.instruction("je __rt_data_uri_err2");                               // neither: illegal media type
    emitter.label("__rt_data_uri_have_meta");
    emitter.instruction("cmp rdi, -1");                                         // no '/': the meta can only be ";base64"
    emitter.instruction("je __rt_data_uri_only_base64");                        // check that
    emitter.instruction("cmp rsi, -1");                                         // no ';': the media type is the whole meta
    emitter.instruction("je __rt_data_uri_media");                              // take it
    emitter.instruction("cmp rdi, rsi");                                        // '/' before the first ';'?
    emitter.instruction("jl __rt_data_uri_media");                              // yes: a media type then parameters
    emitter.label("__rt_data_uri_only_base64");
    emitter.instruction("test rsi, rsi");                                       // must start with ';'
    emitter.instruction("jnz __rt_data_uri_err2");                              // no
    emitter.instruction("cmp rcx, 7");                                          // exactly ";base64"?
    emitter.instruction("jne __rt_data_uri_err2");                              // no
    emitter.instruction("mov rax, QWORD PTR [r9]");                             // ";base64," (the comma is the eighth byte)
    abi::emit_load_int_immediate(emitter, "r8", i64::from_le_bytes(*b";base64,"));
    emitter.instruction("cmp rax, r8");                                         // matches?
    emitter.instruction("jne __rt_data_uri_err2");                              // no
    emitter.instruction(&format!("mov {}, 1", FLAG));                           // base64 payload
    emitter.instruction("jmp __rt_data_uri_data");                              // decode it
    emitter.label("__rt_data_uri_media");
    emitter.instruction("mov r11, rcx");                                        // q = end of the media type: the meta end ...
    emitter.instruction("cmp rsi, -1");                                         // ... or the first ';'
    emitter.instruction("cmovne r11, rsi");                                     // the ';' when there is one
    emitter.instruction("mov rdx, rcx");                                        // m = meta bytes left
    emitter.instruction("sub rdx, r11");                                        // after the media type
    emitter.instruction(&format!("mov {}, r11", Q));                            // keep q
    emitter.instruction(&format!("mov {}, rdx", M));                            // keep m
    emitter.label("__rt_data_uri_params");
    emitter.instruction(&format!("mov r11, {}", Q));                            // q
    emitter.instruction(&format!("mov rdx, {}", M));                            // m
    emitter.instruction("test rdx, rdx");                                       // nothing left?
    emitter.instruction("jz __rt_data_uri_params_done");                        // done
    emitter.instruction("cmp BYTE PTR [r9 + r11], 59");                         // ';' starts a parameter
    emitter.instruction("jne __rt_data_uri_params_done");                       // no
    emitter.instruction("add r11, 1");                                          // skip the ';'
    emitter.instruction("sub rdx, 1");                                          // one byte less
    emitter.instruction(&format!("mov {}, r11", Q));                            // keep q
    emitter.instruction(&format!("mov {}, rdx", M));                            // keep m
    emitter.instruction("mov rsi, -1");                                         // first '=' in the parameter (-1: none)
    emitter.instruction("mov rdi, -1");                                         // first ';' in the parameter (-1: none)
    emitter.instruction("xor r8d, r8d");                                        // scan index
    emitter.label("__rt_data_uri_pscan");
    emitter.instruction("cmp r8, rdx");                                         // scanned what is left?
    emitter.instruction("jge __rt_data_uri_pscanned");                          // yes
    emitter.instruction("lea rax, [r11 + r8]");                                 // absolute index
    emitter.instruction("movzx eax, BYTE PTR [r9 + rax]");                      // byte
    emitter.instruction("cmp al, 61");                                          // '='?
    emitter.instruction("jne __rt_data_uri_pscan_semi");                        // no
    emitter.instruction("cmp rsi, -1");                                         // still unset?
    emitter.instruction("jne __rt_data_uri_pscan_semi");                        // already seen
    emitter.instruction("mov rsi, r8");                                         // remember the first '='
    emitter.label("__rt_data_uri_pscan_semi");
    emitter.instruction("cmp al, 59");                                          // ';'?
    emitter.instruction("jne __rt_data_uri_pscan_next");                        // no
    emitter.instruction("cmp rdi, -1");                                         // still unset?
    emitter.instruction("jne __rt_data_uri_pscan_next");                        // already seen
    emitter.instruction("mov rdi, r8");                                         // remember the first ';'
    emitter.label("__rt_data_uri_pscan_next");
    emitter.instruction("add r8, 1");                                           // next byte
    emitter.instruction("jmp __rt_data_uri_pscan");                             // keep scanning
    emitter.label("__rt_data_uri_pscanned");
    emitter.instruction("cmp rsi, -1");                                         // no '=': it can only be "base64"
    emitter.instruction("je __rt_data_uri_pbase");                              // check that
    emitter.instruction("cmp rdi, -1");                                         // no ';' after the '=': a name=value pair
    emitter.instruction("je __rt_data_uri_pparam");                             // take it
    emitter.instruction("cmp rdi, rsi");                                        // ';' before '='?
    emitter.instruction("jl __rt_data_uri_pbase");                              // yes: it can only be "base64"
    emitter.label("__rt_data_uri_pparam");
    emitter.instruction("mov rax, rdx");                                        // the pair ends at the meta end ...
    emitter.instruction("cmp rdi, -1");                                         // ... or the next ';'
    emitter.instruction("cmovne rax, rdi");                                     // the ';' when there is one
    emitter.instruction("add r11, rax");                                        // consume the pair
    emitter.instruction("sub rdx, rax");                                        // consume the pair
    emitter.instruction(&format!("mov {}, r11", Q));                            // keep q
    emitter.instruction(&format!("mov {}, rdx", M));                            // keep m
    emitter.instruction("jmp __rt_data_uri_params");                            // next parameter
    emitter.label("__rt_data_uri_pbase");
    emitter.instruction("cmp rdx, 6");                                          // exactly "base64" left?
    emitter.instruction("jne __rt_data_uri_err3");                              // no: illegal parameter
    emitter.instruction("lea rax, [r9 + r11]");                                 // the six bytes
    emitter.instruction("cmp DWORD PTR [rax], 0x65736162");                     // "base"
    emitter.instruction("jne __rt_data_uri_err3");                              // no
    emitter.instruction("cmp WORD PTR [rax + 4], 0x3436");                      // "64"
    emitter.instruction("jne __rt_data_uri_err3");                              // no
    emitter.instruction(&format!("mov {}, 1", FLAG));                           // base64 payload
    emitter.instruction("add r11, 6");                                          // consume "base64"
    emitter.instruction("sub rdx, 6");                                          // consume "base64"
    emitter.instruction(&format!("mov {}, r11", Q));                            // keep q
    emitter.instruction(&format!("mov {}, rdx", M));                            // keep m
    emitter.label("__rt_data_uri_params_done");
    emitter.instruction(&format!("cmp {}, 0", M));                              // bytes left over?
    emitter.instruction("jne __rt_data_uri_err5");                              // illegal URL
    emitter.label("__rt_data_uri_data");
    emitter.instruction(&format!("mov r9, {}", P));                             // payload cursor
    emitter.instruction(&format!("mov rcx, {}", C));                            // meta length
    emitter.instruction(&format!("mov rdx, {}", N));                            // remaining length
    emitter.instruction("lea rax, [r9 + rcx + 1]");                             // skip the meta and the comma
    emitter.instruction("sub rdx, rcx");                                        // payload length
    emitter.instruction("sub rdx, 1");                                          // payload length
    emitter.instruction(&format!("cmp {}, 0", FLAG));                           // base64 payload?
    emitter.instruction("jne __rt_data_uri_b64");                               // yes
    emitter.instruction("call __rt_urldecode");                                 // php_url_decode: '+' and %XX
    emitter.instruction("xor r8d, r8d");                                        // success
    emitter.instruction("jmp __rt_data_uri_ret");                               // return
    emitter.label("__rt_data_uri_b64");
    emitter.instruction("mov edi, 1");                                          // strict decoding
    emitter.instruction("call __rt_base64_decode");                             // r8 = 1 ok, rax/rdx = payload
    emitter.instruction("test r8, r8");                                         // decoded?
    emitter.instruction("jz __rt_data_uri_err4");                               // undecodable payload
    emitter.instruction("xor r8d, r8d");                                        // success
    emitter.instruction("jmp __rt_data_uri_ret");                               // return
    for code in 1..=5 {
        emitter.label(&format!("__rt_data_uri_err{}", code));
        emitter.instruction(&format!("mov r8d, {}", code));                     // error code
        emitter.instruction("jmp __rt_data_uri_ret");                           // return
    }
    emitter.label("__rt_data_uri_ret");
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // r8 = status

    // ---- __rt_data_uri_fail: rax/rdx = URL, r8 = error code: emits php's warning ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_fail");
    emitter.instruction("mov rdi, rax");                                        // URL pointer for the formatter
    emitter.instruction("mov rsi, rdx");                                        // URL length for the formatter
    for (i, (symbol, text)) in DATA_URI_REASONS.iter().enumerate() {
        emitter.instruction(&format!("cmp r8, {}", i + 1));                     // is it this error?
        emitter.instruction(&format!("jne __rt_data_uri_fail_next{}", i));      // no
        abi::emit_symbol_address(emitter, "rdx", symbol);
        emitter.instruction(&format!("mov ecx, {}", text.len() + 1));           // reason length with the newline
        emitter.instruction("jmp __rt_open_failed");                            // report through the shared formatter
        emitter.label(&format!("__rt_data_uri_fail_next{}", i));
    }
    emitter.instruction("jmp __rt_open_failed");                                // unreachable: every code is listed

    // ---- __rt_data_uri_open: rax/rdx = URL -> rax = fd or -1 (warned) ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_open");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame base
    emitter.instruction("sub rsp, 32");                                         // slots for the URL and the descriptor
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the URL pointer for the warning
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the URL length for the warning
    emitter.instruction("call __rt_data_uri_decode");                           // parse and decode
    emitter.instruction("test r8, r8");                                         // malformed?
    emitter.instruction("jnz __rt_data_uri_open_fail");                         // yes
    emitter.instruction("mov rdi, rax");                                        // payload pointer
    emitter.instruction("mov rsi, rdx");                                        // payload length
    emitter.instruction("call __rt_data_stream");                               // back it with a readable stream
    emitter.instruction("test rax, rax");                                       // did the stream open?
    emitter.instruction("js __rt_data_uri_open_ret");                           // no: nothing was allocated
    emitter.instruction("mov r10, 1");                                          // php's data: wrapper opens a hidden inner stream right after the outer one
    abi::emit_store_reg_to_symbol(emitter, "r10", "_resource_id_skip", 0);      // the next minted id is followed by one skipped id
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // keep the descriptor
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the URL pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // the URL length
    emitter.instruction("call __rt_str_persist");                               // own a copy: stream_get_meta_data() reports and parses it
    emitter.instruction("mov r10, QWORD PTR [rbp - 24]");                       // the descriptor
    emitter.instruction("cmp r10, 256");                                        // the URL table covers 256 descriptors
    emitter.instruction("jae __rt_data_uri_open_fd");                           // higher ones report no data: metadata
    emitter.instruction("shl r10, 4");                                          // entry offset = fd * 16
    abi::emit_symbol_address(emitter, "r11", "_data_uri_urls");
    emitter.instruction("mov QWORD PTR [r11 + r10], rax");                      // remember the URL pointer for this descriptor
    emitter.instruction("mov QWORD PTR [r11 + r10 + 8], rdx");                  // and its length
    emitter.label("__rt_data_uri_open_fd");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // the descriptor
    emitter.instruction("jmp __rt_data_uri_open_ret");                          // return the descriptor
    emitter.label("__rt_data_uri_open_fail");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the URL pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // the URL length
    emitter.instruction("call __rt_data_uri_fail");                             // "fopen(<url>): Failed to open stream: rfc2397: ..."
    emitter.instruction("mov rax, -1");                                         // failure
    emitter.label("__rt_data_uri_open_ret");
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // rax = fd or -1

    // ---- __rt_data_uri_read: rax/rdx = URL -> rax/rdx = owned payload, or null (warned) ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_read");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame base
    emitter.instruction("sub rsp, 16");                                         // slots for the URL
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the URL pointer for the warning
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the URL length for the warning
    emitter.instruction("call __rt_data_uri_decode");                           // parse and decode
    emitter.instruction("test r8, r8");                                         // malformed?
    emitter.instruction("jnz __rt_data_uri_read_fail");                         // yes
    emitter.instruction("call __rt_str_persist");                               // own the payload before the scratch is reused
    emitter.instruction("jmp __rt_data_uri_read_ret");                          // return it
    emitter.label("__rt_data_uri_read_fail");
    abi::emit_load_symbol_to_reg(emitter, "r11", "_wrapper_open_fn", 0);
    emitter.instruction("test r11, r11");                                       // did the caller (file()) already name itself?
    emitter.instruction("jnz __rt_data_uri_read_named");                        // yes
    emitter.instruction("mov r10, 1");                                          // name file_get_contents() in the warning
    abi::emit_store_reg_to_symbol(emitter, "r10", "_wrapper_open_fn", 0);
    emitter.label("__rt_data_uri_read_named");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the URL pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // the URL length
    emitter.instruction("call __rt_data_uri_fail");                             // "<function>(<url>): Failed to open stream: rfc2397: ..."
    abi::emit_load_symbol_to_reg(emitter, "r11", "_wrapper_open_fn", 0);
    emitter.instruction("cmp r11, 1");                                          // did this routine name file_get_contents()?
    emitter.instruction("jne __rt_data_uri_read_nulled");                       // no: the caller resets its own name
    emitter.instruction("xor r10d, r10d");                                      // back to the fopen() wording for the next opener
    abi::emit_store_reg_to_symbol(emitter, "r10", "_wrapper_open_fn", 0);
    emitter.label("__rt_data_uri_read_nulled");
    emitter.instruction("xor eax, eax");                                        // null string pointer: PHP false
    emitter.instruction("xor edx, edx");                                        // zero length
    emitter.label("__rt_data_uri_read_ret");
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // rax/rdx = payload

    // ---- __rt_file_read_payload: rax/rdx = path -> rax/rdx = owned payload (file() and readers) ----
    emitter.blank();
    emitter.label_global("__rt_file_read_payload");
    emitter.instruction("cmp rdx, 5");                                          // room for "data:"?
    emitter.instruction("jl __rt_file_read_plain");                             // no
    emitter.instruction("mov r11d, DWORD PTR [rax]");                           // first four path bytes
    emitter.instruction("or r11d, 0x20202020");                                 // scheme names compare case-insensitively
    emitter.instruction("cmp r11d, 0x61746164");                                // "data"?
    emitter.instruction("jne __rt_file_read_plain");                            // no
    emitter.instruction("cmp BYTE PTR [rax + 4], 58");                          // ':'?
    emitter.instruction("jne __rt_file_read_plain");                            // no
    emitter.instruction("jmp __rt_data_uri_read");                              // tail-call the data: reader
    emitter.label("__rt_file_read_plain");
    emitter.instruction("jmp __rt_file_get_contents");                          // an ordinary path

    // ---- __rt_readfile_data: rax/rdx = "data:" URL -> rax = bytes written, or -2 (warned) ----
    emitter.blank();
    emitter.label_global("__rt_readfile_data");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame base
    emitter.instruction("sub rsp, 16");                                         // slots for the payload
    emitter.instruction("mov r10, 3");                                          // name readfile() in a malformed-URL warning
    abi::emit_store_reg_to_symbol(emitter, "r10", "_wrapper_open_fn", 0);
    emitter.instruction("call __rt_data_uri_read");                             // decode: rax/rdx = owned payload, or null (warned)
    emitter.instruction("xor r10d, r10d");                                      // back to the fopen() wording for the next opener
    abi::emit_store_reg_to_symbol(emitter, "r10", "_wrapper_open_fn", 0);
    emitter.instruction("test rax, rax");                                       // malformed URL?
    emitter.instruction("jz __rt_readfile_data_fail");                          // PHP false
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the payload block
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // keep the byte count
    emitter.instruction("mov rsi, rax");                                        // payload pointer for the stdout sink
    emitter.instruction("call __rt_vd_write");                                  // write rsi/rdx through the ob/web-aware stdout sink
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // the payload block
    emitter.instruction("call __rt_heap_free_safe");                            // release it
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // bytes written
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // rax = count
    emitter.label("__rt_readfile_data_fail");
    emitter.instruction("mov rax, -2");                                         // open failure sentinel for PHP false
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // rax = -2
}
