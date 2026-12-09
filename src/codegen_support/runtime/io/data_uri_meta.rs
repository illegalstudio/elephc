//! Purpose:
//! Emits the runtime routines behind `stream_get_meta_data()` on a `data:` stream:
//! `__rt_data_uri_meta` (parses the URL stored for the descriptor and fills the metadata hash),
//! `__rt_dmeta_put_str` (one owned string entry) and `__rt_data_uri_forget_fd` (drops the stored
//! URL when the descriptor is closed).
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::platform` through `emit_data_uri_meta`.
//! - `__rt_stream_get_meta_data` (the lookup in `_data_uri_urls[fd]`) and the `fclose` lowering.
//! - `__rt_data_uri_open` stores the URL, persisted, in `_data_uri_urls[fd]`.
//!
//! Key details:
//! - The key order is php-src's (`php_stream_url_wrap_rfc2397`): `mediatype` when the media type
//!   carries a `/`, every `;name=value` parameter under its own name, `base64`, then the stream's
//!   `wrapper_type`, `stream_type`, `mode`, `unread_bytes`, `seekable` and `uri`.
//! - The URL was validated by `__rt_data_uri_decode` when the stream opened, so the parser
//!   only walks the shape and trusts it. Keys go through the same `__rt_hash_set` the other
//!   dynamic-key runtime array routines use; string values are persisted first.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits the `data:` metadata routines for the active target.
pub fn emit_data_uri_meta(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_x86_64(emitter);
    } else {
        emit_aarch64(emitter);
    }
}

/// Emits one `__rt_hash_set` of an owned-string entry whose key and value are data symbols.
fn put_literal_aarch64(emitter: &mut Emitter, key: &str, key_len: usize, value: &str, value_len: usize) {
    emitter.instruction("ldr x0, [sp, #0]");                                    // the metadata hash
    abi::emit_symbol_address(emitter, "x1", key);                               // key text
    emitter.instruction(&format!("mov x2, #{}", key_len));                      // key length
    abi::emit_symbol_address(emitter, "x3", value);                             // value text
    emitter.instruction(&format!("mov x4, #{}", value_len));                    // value length
    emitter.instruction("bl __rt_dmeta_put_str");                               // insert an owned copy
    emitter.instruction("str x0, [sp, #0]");                                    // keep the possibly regrown hash
}

/// Emits one `__rt_hash_set` of a scalar entry (`tag`: 0 int, 3 bool) with the value in `value`.
fn put_scalar_aarch64(emitter: &mut Emitter, key: &str, key_len: usize, value: &str, tag: u32) {
    emitter.instruction(&format!("mov x3, {}", value));                         // value_lo
    emitter.instruction("mov x4, #0");                                          // value_hi unused
    emitter.instruction(&format!("mov x5, #{}", tag));                          // value tag
    emitter.instruction("ldr x0, [sp, #0]");                                    // the metadata hash
    abi::emit_symbol_address(emitter, "x1", key);                               // key text
    emitter.instruction(&format!("mov x2, #{}", key_len));                      // key length
    emitter.instruction("bl __rt_hash_set");                                    // insert the entry
    emitter.instruction("str x0, [sp, #0]");                                    // keep the possibly regrown hash
}

fn emit_aarch64(emitter: &mut Emitter) {
    // ---- __rt_dmeta_put_str: x0 hash, x1/x2 key, x3/x4 value text -> x0 hash (value persisted) ----
    emitter.blank();
    emitter.comment("--- runtime: data_uri_meta ---");
    emitter.label_global("__rt_dmeta_put_str");
    emitter.instruction("sub sp, sp, #48");                                     // frame for the hash, key and return address
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("stp x0, x1, [sp, #0]");                                // hash and key pointer
    emitter.instruction("str x2, [sp, #16]");                                   // key length
    emitter.instruction("mov x1, x3");                                          // value pointer for the persist helper
    emitter.instruction("mov x2, x4");                                          // value length
    emitter.instruction("bl __rt_str_persist");                                 // x1/x2 = owned copy
    emitter.instruction("mov x3, x1");                                          // value_lo = owned pointer
    emitter.instruction("mov x4, x2");                                          // value_hi = length
    emitter.instruction("mov x5, #1");                                          // value tag = string
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // reload hash and key pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // key length
    emitter.instruction("bl __rt_hash_set");                                    // insert; x0 = updated hash
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // x0 = hash

    // ---- __rt_data_uri_meta: x0 hash, x1/x2 stored URL -> x0 hash with every data: metadata key ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_meta");
    emitter.instruction("sub sp, sp, #112");                                    // frame for the parse state
    emitter.instruction("stp x29, x30, [sp, #96]");                             // save frame pointer and return address
    emitter.instruction("str x0, [sp, #0]");                                    // hash
    emitter.instruction("stp x1, x2, [sp, #64]");                               // the stored URL
    emitter.instruction("str xzr, [sp, #56]");                                  // base64 flag
    emitter.instruction("add x3, x1, #5");                                      // p = after "data:"
    emitter.instruction("add x4, x1, x2");                                      // end of the URL
    emitter.instruction("sub x5, x4, x3");                                      // bytes after the scheme
    emitter.instruction("cmp x5, #2");                                          // room for "//"?
    emitter.instruction("b.lt __rt_dmeta_nostrip");                             // no
    emitter.instruction("ldrb w6, [x3]");                                       // first byte
    emitter.instruction("cmp w6, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_dmeta_nostrip");                             // no
    emitter.instruction("ldrb w6, [x3, #1]");                                   // second byte
    emitter.instruction("cmp w6, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_dmeta_nostrip");                             // no
    emitter.instruction("add x3, x3, #2");                                      // skip "//"
    emitter.label("__rt_dmeta_nostrip");
    emitter.instruction("mov x5, x3");                                          // comma scan pointer
    emitter.label("__rt_dmeta_comma");
    emitter.instruction("cmp x5, x4");                                          // end of the URL?
    emitter.instruction("b.hs __rt_dmeta_found");                               // guard: the decoder guaranteed a comma
    emitter.instruction("ldrb w6, [x5]");                                       // next byte
    emitter.instruction("cmp w6, #44");                                         // ','?
    emitter.instruction("b.eq __rt_dmeta_found");                               // media-type region ends here
    emitter.instruction("add x5, x5, #1");                                      // next byte
    emitter.instruction("b __rt_dmeta_comma");                                  // keep scanning
    emitter.label("__rt_dmeta_found");
    emitter.instruction("sub x6, x5, x3");                                      // media-type region length
    emitter.instruction("cmp x6, #7");                                          // room for ";base64"?
    emitter.instruction("b.lt __rt_dmeta_nob64");                               // no
    emitter.instruction("sub x7, x5, #7");                                      // candidate tail
    abi::emit_symbol_address(emitter, "x8", "_data_uri_b64_tag");
    emitter.instruction("mov x9, #0");                                          // compared bytes
    emitter.label("__rt_dmeta_b64cmp");
    emitter.instruction("ldrb w10, [x7, x9]");                                  // URL byte
    emitter.instruction("ldrb w11, [x8, x9]");                                  // tag byte
    emitter.instruction("orr w10, w10, #0x20");                                 // fold case
    emitter.instruction("cmp w10, w11");                                        // equal?
    emitter.instruction("b.ne __rt_dmeta_nob64");                               // not ";base64"
    emitter.instruction("add x9, x9, #1");                                      // next byte
    emitter.instruction("cmp x9, #7");                                          // all seven?
    emitter.instruction("b.lo __rt_dmeta_b64cmp");                              // keep comparing
    emitter.instruction("mov x5, x7");                                          // the region ends before ";base64"
    emitter.instruction("mov x9, #1");                                          // base64 = true
    emitter.instruction("str x9, [sp, #56]");                                   // keep the flag
    emitter.label("__rt_dmeta_nob64");
    emitter.instruction("stp x3, x5, [sp, #8]");                                // p and the region end
    emitter.instruction("cmp x3, x5");                                          // an empty media-type region?
    emitter.instruction("b.hs __rt_dmeta_done_params");                         // nothing but the payload
    emitter.instruction("mov x6, x3");                                          // scan pointer
    emitter.instruction("mov x7, x5");                                          // first ';' (default: region end)
    emitter.instruction("mov x8, x5");                                          // first '/' (default: region end)
    emitter.label("__rt_dmeta_scan");
    emitter.instruction("cmp x6, x5");                                          // end of the region?
    emitter.instruction("b.hs __rt_dmeta_scan_done");                           // done
    emitter.instruction("ldrb w9, [x6]");                                       // next byte
    emitter.instruction("cmp w9, #59");                                         // ';'?
    emitter.instruction("b.ne __rt_dmeta_not_semi");                            // no
    emitter.instruction("mov x7, x6");                                          // the first ';'
    emitter.instruction("b __rt_dmeta_scan_done");                              // a '/' after it is no media type
    emitter.label("__rt_dmeta_not_semi");
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_dmeta_scan_next");                           // no
    emitter.instruction("cmp x8, x5");                                          // already seen one?
    emitter.instruction("b.ne __rt_dmeta_scan_next");                           // keep the first
    emitter.instruction("mov x8, x6");                                          // the first '/'
    emitter.label("__rt_dmeta_scan_next");
    emitter.instruction("add x6, x6, #1");                                      // next byte
    emitter.instruction("b __rt_dmeta_scan");                                   // keep scanning
    emitter.label("__rt_dmeta_scan_done");
    emitter.instruction("cmp x8, x5");                                          // a '/' before the first ';'?
    emitter.instruction("b.hs __rt_dmeta_params");                              // no media type
    emitter.instruction("str x7, [sp, #8]");                                    // parameters start at the first ';'
    emitter.instruction("sub x4, x7, x3");                                      // media type length
    emitter.instruction("ldr x0, [sp, #0]");                                    // hash
    abi::emit_symbol_address(emitter, "x1", "_meta_key_mediatype");
    emitter.instruction("mov x2, #9");                                          // strlen("mediatype")
    emitter.instruction("bl __rt_dmeta_put_str");                               // x3 still holds the media type start
    emitter.instruction("str x0, [sp, #0]");                                    // keep the hash
    emitter.label("__rt_dmeta_params");
    emitter.instruction("ldp x3, x5, [sp, #8]");                                // p and the region end
    emitter.label("__rt_dmeta_ploop");
    emitter.instruction("cmp x3, x5");                                          // end of the region?
    emitter.instruction("b.hs __rt_dmeta_done_params");                         // done
    emitter.instruction("ldrb w9, [x3]");                                       // next byte
    emitter.instruction("cmp w9, #59");                                         // a ';' starts a parameter
    emitter.instruction("b.ne __rt_dmeta_done_params");                         // anything else ends them
    emitter.instruction("add x3, x3, #1");                                      // key start
    emitter.instruction("mov x6, x3");                                          // key scan pointer
    emitter.label("__rt_dmeta_kscan");
    emitter.instruction("cmp x6, x5");                                          // end of the region?
    emitter.instruction("b.hs __rt_dmeta_done_params");                         // guard: a validated URL has '='
    emitter.instruction("ldrb w9, [x6]");                                       // next byte
    emitter.instruction("cmp w9, #61");                                         // '='?
    emitter.instruction("b.eq __rt_dmeta_kfound");                              // key ends here
    emitter.instruction("add x6, x6, #1");                                      // next byte
    emitter.instruction("b __rt_dmeta_kscan");                                  // keep scanning
    emitter.label("__rt_dmeta_kfound");
    emitter.instruction("add x7, x6, #1");                                      // value start
    emitter.instruction("mov x8, x7");                                          // value scan pointer
    emitter.label("__rt_dmeta_vscan");
    emitter.instruction("cmp x8, x5");                                          // end of the region?
    emitter.instruction("b.hs __rt_dmeta_vdone");                               // value ends here
    emitter.instruction("ldrb w9, [x8]");                                       // next byte
    emitter.instruction("cmp w9, #59");                                         // ';'?
    emitter.instruction("b.eq __rt_dmeta_vdone");                               // value ends here
    emitter.instruction("add x8, x8, #1");                                      // next byte
    emitter.instruction("b __rt_dmeta_vscan");                                  // keep scanning
    emitter.label("__rt_dmeta_vdone");
    emitter.instruction("str x8, [sp, #8]");                                    // the next parameter starts here
    emitter.instruction("ldr x0, [sp, #0]");                                    // hash
    emitter.instruction("mov x1, x3");                                          // key pointer
    emitter.instruction("sub x2, x6, x3");                                      // key length
    emitter.instruction("sub x4, x8, x7");                                      // value length
    emitter.instruction("mov x3, x7");                                          // value pointer
    emitter.instruction("bl __rt_dmeta_put_str");                               // insert name => value
    emitter.instruction("str x0, [sp, #0]");                                    // keep the hash
    emitter.instruction("b __rt_dmeta_params");                                 // next parameter
    emitter.label("__rt_dmeta_done_params");
    emitter.instruction("ldr x9, [sp, #56]");                                   // the base64 flag
    put_scalar_aarch64(emitter, "_meta_key_base64", 6, "x9", 3);
    put_literal_aarch64(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_rfc2397", 7);
    put_literal_aarch64(emitter, "_meta_key_stream_type", 11, "_meta_wrapper_rfc2397", 7);
    put_literal_aarch64(emitter, "_meta_key_mode", 4, "_meta_mode_r", 1);
    put_scalar_aarch64(emitter, "_meta_key_unread_bytes", 12, "#0", 0);
    put_scalar_aarch64(emitter, "_meta_key_seekable", 8, "#1", 3);
    emitter.instruction("ldr x0, [sp, #0]");                                    // hash
    abi::emit_symbol_address(emitter, "x1", "_meta_key_uri");
    emitter.instruction("mov x2, #3");                                          // strlen("uri")
    emitter.instruction("ldp x3, x4, [sp, #64]");                               // the stored URL
    emitter.instruction("bl __rt_dmeta_put_str");                               // insert an owned copy
    emitter.instruction("ldp x29, x30, [sp, #96]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #112");                                    // release the frame
    emitter.instruction("ret");                                                 // x0 = hash

    // ---- __rt_data_uri_forget_fd: x0 = descriptor (preserved); frees the stored URL ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_forget_fd");
    emitter.instruction("cmp x0, #256");                                        // the table covers 256 descriptors
    emitter.instruction("b.hs __rt_data_uri_forget_ret");                       // out of range: nothing stored
    abi::emit_symbol_address(emitter, "x9", "_data_uri_urls");
    emitter.instruction("add x9, x9, x0, lsl #4");                              // entry = base + fd * 16
    emitter.instruction("ldr x10, [x9]");                                       // the stored URL pointer
    emitter.instruction("cbz x10, __rt_data_uri_forget_ret");                   // none stored
    emitter.instruction("sub sp, sp, #32");                                     // frame for the descriptor and return address
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("str x0, [sp, #0]");                                    // keep the descriptor
    emitter.instruction("stp xzr, xzr, [x9]");                                  // clear the entry before freeing
    emitter.instruction("mov x0, x10");                                         // the persisted URL
    emitter.instruction("bl __rt_heap_free_safe");                              // release it
    emitter.instruction("ldr x0, [sp, #0]");                                    // restore the descriptor
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.label("__rt_data_uri_forget_ret");
    emitter.instruction("ret");                                                 // x0 = descriptor
}

/// Emits one owned-string entry from data symbols (hash in `[rbp - 8]`).
fn put_literal_x86(emitter: &mut Emitter, key: &str, key_len: usize, value: &str, value_len: usize) {
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // the metadata hash
    abi::emit_symbol_address(emitter, "rsi", key);                              // key text
    emitter.instruction(&format!("mov edx, {}", key_len));                      // key length
    abi::emit_symbol_address(emitter, "rcx", value);                            // value text
    emitter.instruction(&format!("mov r8d, {}", value_len));                    // value length
    emitter.instruction("call __rt_dmeta_put_str");                             // insert an owned copy
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the possibly regrown hash
}

/// Emits one scalar entry (`tag`: 0 int, 3 bool) with the value in `value`.
fn put_scalar_x86(emitter: &mut Emitter, key: &str, key_len: usize, value: &str, tag: u32) {
    emitter.instruction(&format!("mov rcx, {}", value));                        // value_lo
    emitter.instruction("xor r8d, r8d");                                        // value_hi unused
    emitter.instruction(&format!("mov r9d, {}", tag));                          // value tag
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // the metadata hash
    abi::emit_symbol_address(emitter, "rsi", key);                              // key text
    emitter.instruction(&format!("mov edx, {}", key_len));                      // key length
    emitter.instruction("call __rt_hash_set");                                  // insert the entry
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the possibly regrown hash
}

fn emit_x86_64(emitter: &mut Emitter) {
    // ---- __rt_dmeta_put_str: rdi hash, rsi/rdx key, rcx/r8 value text -> rax hash (value persisted) ----
    emitter.blank();
    emitter.comment("--- runtime: data_uri_meta ---");
    emitter.label_global("__rt_dmeta_put_str");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 32");                                         // spill slots for the hash and key
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // hash
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // key pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // key length
    emitter.instruction("mov rax, rcx");                                        // value pointer for the persist helper
    emitter.instruction("mov rdx, r8");                                         // value length
    emitter.instruction("call __rt_str_persist");                               // rax/rdx = owned copy
    emitter.instruction("mov rcx, rax");                                        // value_lo = owned pointer
    emitter.instruction("mov r8, rdx");                                         // value_hi = length
    emitter.instruction("mov r9d, 1");                                          // value tag = string
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the hash
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the key pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the key length
    emitter.instruction("call __rt_hash_set");                                  // insert; rax = updated hash
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // rax = hash

    // ---- __rt_data_uri_meta: rdi hash, rsi/rdx stored URL -> rax hash with every data: metadata key ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_meta");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame
    emitter.instruction("sub rsp, 64");                                         // parse state
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // hash
    emitter.instruction("mov QWORD PTR [rbp - 40], rsi");                       // URL pointer
    emitter.instruction("mov QWORD PTR [rbp - 48], rdx");                       // URL length
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // base64 flag
    emitter.instruction("lea r10, [rsi + 5]");                                  // p = after "data:"
    emitter.instruction("lea r11, [rsi + rdx]");                                // end of the URL
    emitter.instruction("mov rax, r11");                                        // end
    emitter.instruction("sub rax, r10");                                        // bytes after the scheme
    emitter.instruction("cmp rax, 2");                                          // room for "//"?
    emitter.instruction("jl __rt_dmeta_nostrip");                               // no
    emitter.instruction("cmp BYTE PTR [r10], 47");                              // '/'?
    emitter.instruction("jne __rt_dmeta_nostrip");                              // no
    emitter.instruction("cmp BYTE PTR [r10 + 1], 47");                          // second '/'?
    emitter.instruction("jne __rt_dmeta_nostrip");                              // no
    emitter.instruction("add r10, 2");                                          // skip "//"
    emitter.label("__rt_dmeta_nostrip");
    emitter.instruction("mov rcx, r10");                                        // comma scan pointer
    emitter.label("__rt_dmeta_comma");
    emitter.instruction("cmp rcx, r11");                                        // end of the URL?
    emitter.instruction("jae __rt_dmeta_found");                                // guard: the decoder guaranteed a comma
    emitter.instruction("cmp BYTE PTR [rcx], 44");                              // ','?
    emitter.instruction("je __rt_dmeta_found");                                 // media-type region ends here
    emitter.instruction("add rcx, 1");                                          // next byte
    emitter.instruction("jmp __rt_dmeta_comma");                                // keep scanning
    emitter.label("__rt_dmeta_found");
    emitter.instruction("mov rax, rcx");                                        // region end
    emitter.instruction("sub rax, r10");                                        // region length
    emitter.instruction("cmp rax, 7");                                          // room for ";base64"?
    emitter.instruction("jl __rt_dmeta_nob64");                                 // no
    emitter.instruction("lea rsi, [rcx - 7]");                                  // candidate tail
    abi::emit_symbol_address(emitter, "rdi", "_data_uri_b64_tag");
    emitter.instruction("xor eax, eax");                                        // compared bytes
    emitter.label("__rt_dmeta_b64cmp");
    emitter.instruction("movzx r8d, BYTE PTR [rsi + rax]");                     // URL byte
    emitter.instruction("or r8d, 0x20");                                        // fold case
    emitter.instruction("movzx r9d, BYTE PTR [rdi + rax]");                     // tag byte
    emitter.instruction("cmp r8d, r9d");                                        // equal?
    emitter.instruction("jne __rt_dmeta_nob64");                                // not ";base64"
    emitter.instruction("add rax, 1");                                          // next byte
    emitter.instruction("cmp rax, 7");                                          // all seven?
    emitter.instruction("jb __rt_dmeta_b64cmp");                                // keep comparing
    emitter.instruction("mov rcx, rsi");                                        // the region ends before ";base64"
    emitter.instruction("mov QWORD PTR [rbp - 32], 1");                         // base64 = true
    emitter.label("__rt_dmeta_nob64");
    emitter.instruction("mov QWORD PTR [rbp - 16], r10");                       // p
    emitter.instruction("mov QWORD PTR [rbp - 24], rcx");                       // region end
    emitter.instruction("cmp r10, rcx");                                        // an empty media-type region?
    emitter.instruction("jae __rt_dmeta_done_params");                          // nothing but the payload
    emitter.instruction("mov rsi, r10");                                        // scan pointer
    emitter.instruction("mov rdx, rcx");                                        // first ';' (default: region end)
    emitter.instruction("mov r8, rcx");                                         // first '/' (default: region end)
    emitter.label("__rt_dmeta_scan");
    emitter.instruction("cmp rsi, rcx");                                        // end of the region?
    emitter.instruction("jae __rt_dmeta_scan_done");                            // done
    emitter.instruction("movzx eax, BYTE PTR [rsi]");                           // next byte
    emitter.instruction("cmp eax, 59");                                         // ';'?
    emitter.instruction("jne __rt_dmeta_not_semi");                             // no
    emitter.instruction("mov rdx, rsi");                                        // the first ';'
    emitter.instruction("jmp __rt_dmeta_scan_done");                            // a '/' after it is no media type
    emitter.label("__rt_dmeta_not_semi");
    emitter.instruction("cmp eax, 47");                                         // '/'?
    emitter.instruction("jne __rt_dmeta_scan_next");                            // no
    emitter.instruction("cmp r8, rcx");                                         // already seen one?
    emitter.instruction("jne __rt_dmeta_scan_next");                            // keep the first
    emitter.instruction("mov r8, rsi");                                         // the first '/'
    emitter.label("__rt_dmeta_scan_next");
    emitter.instruction("add rsi, 1");                                          // next byte
    emitter.instruction("jmp __rt_dmeta_scan");                                 // keep scanning
    emitter.label("__rt_dmeta_scan_done");
    emitter.instruction("cmp r8, rcx");                                         // a '/' before the first ';'?
    emitter.instruction("jae __rt_dmeta_params");                               // no media type
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // parameters start at the first ';'
    emitter.instruction("mov r8, rdx");                                         // semi
    emitter.instruction("sub r8, r10");                                         // media type length
    emitter.instruction("mov rcx, r10");                                        // media type start
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // hash
    abi::emit_symbol_address(emitter, "rsi", "_meta_key_mediatype");
    emitter.instruction("mov edx, 9");                                          // strlen("mediatype")
    emitter.instruction("call __rt_dmeta_put_str");                             // insert an owned copy
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the hash
    emitter.label("__rt_dmeta_params");
    emitter.instruction("mov r10, QWORD PTR [rbp - 16]");                       // p
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // region end
    emitter.label("__rt_dmeta_ploop");
    emitter.instruction("cmp r10, r11");                                        // end of the region?
    emitter.instruction("jae __rt_dmeta_done_params");                          // done
    emitter.instruction("cmp BYTE PTR [r10], 59");                              // a ';' starts a parameter
    emitter.instruction("jne __rt_dmeta_done_params");                          // anything else ends them
    emitter.instruction("add r10, 1");                                          // key start
    emitter.instruction("mov r9, r10");                                         // key scan pointer
    emitter.label("__rt_dmeta_kscan");
    emitter.instruction("cmp r9, r11");                                         // end of the region?
    emitter.instruction("jae __rt_dmeta_done_params");                          // guard: a validated URL has '='
    emitter.instruction("cmp BYTE PTR [r9], 61");                               // '='?
    emitter.instruction("je __rt_dmeta_kfound");                                // key ends here
    emitter.instruction("add r9, 1");                                           // next byte
    emitter.instruction("jmp __rt_dmeta_kscan");                                // keep scanning
    emitter.label("__rt_dmeta_kfound");
    emitter.instruction("lea rcx, [r9 + 1]");                                   // value start
    emitter.instruction("mov r8, rcx");                                         // value scan pointer
    emitter.label("__rt_dmeta_vscan");
    emitter.instruction("cmp r8, r11");                                         // end of the region?
    emitter.instruction("jae __rt_dmeta_vdone");                                // value ends here
    emitter.instruction("cmp BYTE PTR [r8], 59");                               // ';'?
    emitter.instruction("je __rt_dmeta_vdone");                                 // value ends here
    emitter.instruction("add r8, 1");                                           // next byte
    emitter.instruction("jmp __rt_dmeta_vscan");                                // keep scanning
    emitter.label("__rt_dmeta_vdone");
    emitter.instruction("mov QWORD PTR [rbp - 16], r8");                        // the next parameter starts here
    emitter.instruction("mov rsi, r10");                                        // key pointer
    emitter.instruction("mov rdx, r9");                                         // key end
    emitter.instruction("sub rdx, r10");                                        // key length
    emitter.instruction("sub r8, rcx");                                         // value length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // hash
    emitter.instruction("call __rt_dmeta_put_str");                             // insert name => value
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // keep the hash
    emitter.instruction("jmp __rt_dmeta_params");                               // next parameter
    emitter.label("__rt_dmeta_done_params");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // the base64 flag
    put_scalar_x86(emitter, "_meta_key_base64", 6, "rax", 3);
    put_literal_x86(emitter, "_meta_key_wrapper_type", 12, "_meta_wrapper_rfc2397", 7);
    put_literal_x86(emitter, "_meta_key_stream_type", 11, "_meta_wrapper_rfc2397", 7);
    put_literal_x86(emitter, "_meta_key_mode", 4, "_meta_mode_r", 1);
    put_scalar_x86(emitter, "_meta_key_unread_bytes", 12, "0", 0);
    put_scalar_x86(emitter, "_meta_key_seekable", 8, "1", 3);
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // hash
    abi::emit_symbol_address(emitter, "rsi", "_meta_key_uri");
    emitter.instruction("mov edx, 3");                                          // strlen("uri")
    emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                       // the stored URL
    emitter.instruction("mov r8, QWORD PTR [rbp - 48]");                        // its length
    emitter.instruction("call __rt_dmeta_put_str");                             // insert an owned copy
    emitter.instruction("leave");                                               // release the frame
    emitter.instruction("ret");                                                 // rax = hash

    // ---- __rt_data_uri_forget_fd: rax = descriptor (preserved); frees the stored URL ----
    emitter.blank();
    emitter.label_global("__rt_data_uri_forget_fd");
    emitter.instruction("cmp rax, 256");                                        // the table covers 256 descriptors
    emitter.instruction("jae __rt_data_uri_forget_ret");                        // out of range: nothing stored
    abi::emit_symbol_address(emitter, "r10", "_data_uri_urls");
    emitter.instruction("mov r11, rax");                                        // descriptor
    emitter.instruction("shl r11, 4");                                          // entry offset = fd * 16
    emitter.instruction("add r10, r11");                                        // entry address
    emitter.instruction("mov rdi, QWORD PTR [r10]");                            // the stored URL pointer
    emitter.instruction("test rdi, rdi");                                       // anything stored?
    emitter.instruction("jz __rt_data_uri_forget_ret");                         // no
    emitter.instruction("mov QWORD PTR [r10], 0");                              // clear the entry before freeing
    emitter.instruction("mov QWORD PTR [r10 + 8], 0");                          // clear its length
    emitter.instruction("push rax");                                            // keep the descriptor (and re-align the stack for the call)
    emitter.instruction("mov rax, rdi");                                        // heap_free_safe takes the pointer in rax
    emitter.instruction("call __rt_heap_free_safe");                            // release the persisted URL
    emitter.instruction("pop rax");                                             // restore the descriptor
    emitter.label("__rt_data_uri_forget_ret");
    emitter.instruction("ret");                                                 // rax = descriptor
}
