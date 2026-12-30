//! Purpose:
//! Emits the `https://` wrapper runtime helper `__rt_https_open`.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - `__rt_https_open` is the entry point invoked by the `https://` `fopen` lowering.
//!
//! Key details:
//! - v1 issues a single HTTP/1.0 `GET` over a TLS-secured TCP connection: it
//!   establishes the TLS session through elephc-tls, sends the compile-time-built
//!   request, reads the whole response until the server closes, locates the
//!   `CRLFCRLF` header/body separator, and copies the body into an anonymous
//!   temp file whose descriptor is the readable stream.
//! - The response is buffered in the 1 MiB `_https_resp_buf`; a larger response
//!   is truncated. HTTP/1.0 + `Connection: close` keeps the body close-framed.
//! - All elephc-tls C entry points are invoked through the runtime function
//!   pointers (`_elephc_tls_*_fn`) so the shared runtime carries no direct
//!   elephc-tls symbol reference — only programs that actually open https URLs
//!   pull in `-lelephc_tls` at link time.

use elephc_memoir::buffers::io_scratch;

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Capacity of the `_https_resp_buf` response buffer, in bytes.
const HTTPS_RESP_BUF_SIZE: i64 = io_scratch::HTTPS_RESPONSE.bytes as i64;

/// Emits the `__rt_https_open` runtime helper.
/// Input:  AArch64 x0/x1 = host, x2 = port, x3/x4 = request.
///         x86_64  rdi/rsi = host, rdx = port, rcx/r8 = request.
/// Output: a readable descriptor for the response body, or -1 on failure.
pub fn emit_https(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_https_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: https_open ---");
    emitter.label_global("__rt_https_open");

    // Frame (80 bytes): [0]=tls handle [8]=req ptr [16]=req len
    //                   [24]=response len [32]=body start [40]=temp fd.
    emitter.instruction("sub sp, sp, #80");                                     // allocate the helper frame
    emitter.instruction("stp x29, x30, [sp, #64]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #64");                                    // establish the helper frame pointer
    emitter.instruction("str x3, [sp, #8]");                                    // save the HTTP request pointer
    emitter.instruction("str x4, [sp, #16]");                                   // save the HTTP request length

    // -- elephc_tls_connect(host, host_len, port, cafile_ptr, cafile_len) --
    //    Pick the connect variant from the ssl context: ssl.cafile (custom CA
    //    bundle) wins, then ssl.capath, then the per-check relaxations
    //    (verify_peer / verify_peer_name / allow_self_signed), else the secure
    //    default. The call always passes the extra args; the variants that do
    //    not use them ignore them, so one call site serves all of them.
    emitter.instruction("stp x0, x1, [sp, #-16]!");                             // save host_ptr/host_len across the context lookups
    emitter.instruction("str x2, [sp, #-16]!");                                 // save port (16 bytes for stack alignment)
    emitter.instruction("sub sp, sp, #64");                                     // option descriptor handed to the relaxed variant
    // Descriptor layout (mirrors elephc-tls RelaxedOptions): [0]=peer_name ptr
    // [8]=len, [16]=cafile ptr [24]=len, [32]=capath ptr [40]=len, [48]=flag
    // word, [56]=bool probe scratch. Strings stay 0/0 when the option is absent.
    emitter.instruction("stp xzr, xzr, [sp, #0]");                              // peer_name = absent
    emitter.instruction("stp xzr, xzr, [sp, #16]");                             // cafile = absent
    emitter.instruction("stp xzr, xzr, [sp, #32]");                             // capath = absent
    emitter.instruction("stp xzr, xzr, [sp, #48]");                             // flag word = nothing relaxed, scratch cleared
    emit_string_probe_aarch64(emitter, "_ssl_peer_name_key_str", 9, 0);
    emit_string_probe_aarch64(emitter, "_ssl_cafile_key_str", 6, 16);
    emit_string_probe_aarch64(emitter, "_ssl_capath_key_str", 6, 32);
    // Each ssl boolean option relaxes ONLY its own check, so the options are
    // folded into the flag word: bit0 = verify_peer false (skip the chain
    // check), bit1 = verify_peer_name false (skip the host-name check),
    // bit2 = allow_self_signed true (accept a depth-zero self-signed leaf).
    // An absent option, or a value of an unsupported type, keeps the strict
    // default. Nothing set at all → the plain secure variant; anything set
    // (a relaxation, peer_name, cafile or capath) → the relaxed variant, which
    // applies every option independently like php.
    emit_flag_probe_aarch64(emitter, "_ssl_verify_peer_key_str", 11, 0, 1);
    emit_flag_probe_aarch64(emitter, "_ssl_verify_peer_name_key_str", 16, 0, 2);
    emit_flag_probe_aarch64(emitter, "_ssl_allow_self_signed_key_str", 17, 1, 4);
    emitter.instruction("ldr x9, [sp, #48]");                                   // flag word
    emitter.instruction("ldr x10, [sp, #8]");                                   // peer_name length
    emitter.instruction("orr x9, x9, x10");                                     // merge peer_name presence
    emitter.instruction("ldr x10, [sp, #24]");                                  // cafile length
    emitter.instruction("orr x9, x9, x10");                                     // merge cafile presence
    emitter.instruction("ldr x10, [sp, #40]");                                  // capath length
    emitter.instruction("orr x9, x9, x10");                                     // merge capath presence
    emitter.instruction("cbnz x9, __rt_https_open_relaxed_aarch64");            // any option set → relaxed variant
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_connect_fn");
    emitter.instruction("ldr x9, [x9]");                                        // secure variant address
    emitter.instruction("b __rt_https_open_have_fn_aarch64");                   // continue at target label
    emitter.label("__rt_https_open_relaxed_aarch64");
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_connect_relaxed_fn");
    emitter.instruction("ldr x9, [x9]");                                        // relaxed variant address
    emitter.instruction("mov x3, sp");                                          // descriptor pointer → connect arg 3
    emitter.label("__rt_https_open_have_fn_aarch64");
    emitter.instruction("ldr x2, [sp, #64]");                                   // reload port (the descriptor stays live for the call)
    emitter.instruction("ldp x0, x1, [sp, #80]");                               // reload host_ptr/host_len
    emitter.instruction("cbz x9, __rt_https_open_nofn_aarch64");                // missing elephc-tls runtime means HTTPS open fails closed
    emitter.instruction("blr x9");                                              // open the TLS session, x0 = handle
    emitter.instruction("add sp, sp, #96");                                     // release descriptor, port and host slots
    emitter.instruction("cmp x0, #0");                                          // did the TLS handshake fail?
    emitter.instruction("b.lt __rt_https_open_fail");                           // negative handle means TLS connect failed
    emitter.instruction("str x0, [sp, #0]");                                    // save the TLS session handle

    // -- elephc_tls_write(handle, req_ptr, req_len) --
    emitter.instruction("ldr x1, [sp, #8]");                                    // request pointer for the TLS write
    emitter.instruction("ldr x2, [sp, #16]");                                   // request length for the TLS write
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_write_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the elephc_tls_write entry pointer
    emitter.instruction("str xzr, [sp, #24]");                                  // ensure a failed initial TLS write has no received response bytes
    emitter.instruction("blr x9");                                              // send the HTTP request through TLS
    emitter.instruction("cmp x0, #0");                                          // check whether request transmission or its deferred handshake failed
    emitter.instruction("b.lt __rt_https_open_read_error");                     // close the failed session while retaining the bridge's cause

    // -- read the whole TLS-decrypted response into _https_resp_buf --
    emitter.instruction("str xzr, [sp, #24]");                                  // accumulated response length = 0
    emitter.label("__rt_https_open_read");
    emitter.instruction("ldr x0, [sp, #0]");                                    // TLS handle for the read
    io_scratch::HTTPS_RESPONSE.emit_address(emitter, "x1");
    emitter.instruction("ldr x9, [sp, #24]");                                   // response bytes already buffered
    emitter.instruction("add x1, x1, x9");                                      // read into the buffer past the buffered bytes
    emitter.instruction(&format!("mov x2, #{}", HTTPS_RESP_BUF_SIZE));          // response buffer capacity
    emitter.instruction("subs x2, x2, x9");                                     // remaining buffer capacity
    emitter.instruction("b.le __rt_https_open_read_done");                      // stop when the response buffer is full
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_read_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the elephc_tls_read entry pointer
    emitter.instruction("blr x9");                                              // read more decrypted bytes from the TLS session
    emitter.instruction("cmp x0, #0");                                          // did the read hit EOF or fail?
    emitter.instruction("b.lt __rt_https_open_read_error");                     // preserve a TLS failure before any response bytes arrive
    emitter.instruction("b.eq __rt_https_open_read_done");                      // finish on a clean TLS EOF
    emitter.instruction("ldr x9, [sp, #24]");                                   // reload the accumulated response length
    emitter.instruction("add x9, x9, x0");                                      // advance by the bytes just read
    emitter.instruction("str x9, [sp, #24]");                                   // store the updated response length
    emitter.instruction("b __rt_https_open_read");                              // continue reading the TLS response
    emitter.label("__rt_https_open_read_done");

    // -- elephc_tls_close(handle): send close_notify and drop the session --
    emitter.instruction("ldr x0, [sp, #0]");                                    // TLS handle for the close
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_close_fn");
    emitter.instruction("ldr x9, [x9]");                                        // load the elephc_tls_close entry pointer
    emitter.instruction("blr x9");                                              // shut the TLS session down cleanly

    // -- scan for the CRLFCRLF that separates headers from the body --
    io_scratch::HTTPS_RESPONSE.emit_address(emitter, "x4");
    emitter.instruction("ldr x5, [sp, #24]");                                   // response length
    emitter.instruction("str xzr, [sp, #32]");                                  // body start = 0 when no separator is found
    emitter.instruction("mov x6, #0");                                          // response scan index
    emitter.label("__rt_https_open_scan");
    emitter.instruction("add x7, x6, #4");                                      // index just past a 4-byte separator
    emitter.instruction("cmp x7, x5");                                          // is there room for CRLFCRLF at this index?
    emitter.instruction("b.gt __rt_https_open_body");                           // no separator found: treat all bytes as body
    emitter.instruction("ldrb w8, [x4, x6]");                                   // separator byte 0
    emitter.instruction("cmp w8, #13");                                         // is it carriage return?
    emitter.instruction("b.ne __rt_https_open_scan_next");                      // not a separator start
    emitter.instruction("add x9, x6, #1");                                      // index of separator byte 1
    emitter.instruction("ldrb w8, [x4, x9]");                                   // separator byte 1
    emitter.instruction("cmp w8, #10");                                         // is it line feed?
    emitter.instruction("b.ne __rt_https_open_scan_next");                      // not the separator
    emitter.instruction("add x9, x6, #2");                                      // index of separator byte 2
    emitter.instruction("ldrb w8, [x4, x9]");                                   // separator byte 2
    emitter.instruction("cmp w8, #13");                                         // is it carriage return?
    emitter.instruction("b.ne __rt_https_open_scan_next");                      // not the separator
    emitter.instruction("add x9, x6, #3");                                      // index of separator byte 3
    emitter.instruction("ldrb w8, [x4, x9]");                                   // separator byte 3
    emitter.instruction("cmp w8, #10");                                         // is it line feed?
    emitter.instruction("b.ne __rt_https_open_scan_next");                      // not the separator
    emitter.instruction("add x6, x6, #4");                                      // the body begins just past CRLFCRLF
    emitter.instruction("str x6, [sp, #32]");                                   // save the body start offset
    emitter.instruction("b __rt_https_open_body");                              // headers are stripped
    emitter.label("__rt_https_open_scan_next");
    emitter.instruction("add x6, x6, #1");                                      // advance the scan index
    emitter.instruction("b __rt_https_open_scan");                              // keep scanning for the separator
    emitter.label("__rt_https_open_body");

    // -- back the body with an anonymous temp file --
    emitter.instruction("bl __rt_tmpfile");                                     // create an unlinked temp file, x0 = fd
    emitter.instruction("cmp x0, #0");                                          // did tmpfile fail?
    emitter.instruction("b.lt __rt_https_open_fail");                           // propagate the failure
    emitter.instruction("str x0, [sp, #40]");                                   // save the temp-file descriptor

    // -- write(temp, body, body length) --
    io_scratch::HTTPS_RESPONSE.emit_address(emitter, "x1");
    emitter.instruction("ldr x9, [sp, #32]");                                   // body start offset
    emitter.instruction("add x1, x1, x9");                                      // body pointer = buffer + body start
    emitter.instruction("ldr x10, [sp, #24]");                                  // response length
    emitter.instruction("sub x2, x10, x9");                                     // body length = response length - body start
    emitter.syscall(4);

    // -- lseek(temp, 0, SEEK_SET): rewind so the stream reads from the start --
    emitter.instruction("ldr x0, [sp, #40]");                                   // reload the temp-file descriptor
    emitter.instruction("mov x1, #0");                                          // offset = 0
    emitter.instruction("mov x2, #0");                                          // whence = SEEK_SET
    emitter.syscall(199);

    emitter.instruction("ldr x0, [sp, #40]");                                   // return the rewound body descriptor
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the https:// stream descriptor

    // -- no TLS entry point published: drop the connect slots, then fail closed --
    emitter.label("__rt_https_open_nofn_aarch64");
    emitter.instruction("add sp, sp, #96");                                     // release descriptor, port and host slots
    emitter.instruction("b __rt_https_open_fail");                              // report the failed open

    // -- reject a failed handshake while preserving the existing partial-response EOF behavior --
    emitter.label("__rt_https_open_read_error");
    emitter.instruction("ldr x9, [sp, #24]");                                   // test whether any response bytes preceded the read error
    emitter.instruction("cbnz x9, __rt_https_open_read_done");                  // retain received bytes when a peer omits close_notify
    emitter.instruction("ldr x0, [sp, #0]");                                    // close the TLS session whose first response read failed
    abi::emit_load_symbol_to_reg(emitter, "x9", "_elephc_tls_close_fn", 0);
    emitter.instruction("blr x9");                                              // release the failed session without clearing its recorded cause
    emitter.instruction("b __rt_https_open_fail");                              // return failure rather than an empty successful response
    emitter.label("__rt_https_open_fail");
    abi::emit_store_imm_to_symbol(emitter, "_stream_error_tls", 0, 1);
    emitter.instruction("mov x0, #-1");                                         // -1 signals a failed https:// open
    emitter.instruction("ldp x29, x30, [sp, #64]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #80");                                     // release the helper frame
    emitter.instruction("ret");                                                 // return the failure result
}

/// Emits the Linux x86_64 stream runtime helper for https.
fn emit_https_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: https_open ---");
    emitter.label_global("__rt_https_open");

    // Frame (rbp-relative): [-8]=tls handle [-16]=host ptr [-24]=host len
    //                       [-32]=port [-40]=req ptr [-48]=req len
    //                       [-56]=response len [-64]=body start [-72]=temp fd.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 192");                                        // reserve the helper spill slots plus the option descriptor at -176..-113
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // save the host pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rsi");                       // save the host length
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // save the port number
    emitter.instruction("mov QWORD PTR [rbp - 40], rcx");                       // save the request pointer
    emitter.instruction("mov QWORD PTR [rbp - 48], r8");                        // save the request length

    // -- pick the connect fn (r11) from the ssl context: cafile, capath, the
    //    per-check relaxations, else the secure default. The call always passes
    //    the extra args (rcx/r8/r9); variants that do not use them ignore them.
    // Descriptor layout (mirrors elephc-tls RelaxedOptions), rbp-relative:
    // [-176]=peer_name ptr [-168]=len, [-160]=cafile ptr [-152]=len,
    // [-144]=capath ptr [-136]=len, [-128]=flag word, [-120]=bool probe scratch.
    // Strings stay 0/0 when the option is absent.
    for offset in [176, 160, 144, 128] {
        emitter.instruction(&format!("mov QWORD PTR [rbp - {}], 0", offset));   // clear the descriptor pair
        emitter.instruction(&format!("mov QWORD PTR [rbp - {}], 0", offset - 8)); // clear the descriptor pair
    }
    emit_string_probe_x86_64(emitter, "_ssl_peer_name_key_str", 9, 176);
    emit_string_probe_x86_64(emitter, "_ssl_cafile_key_str", 6, 160);
    emit_string_probe_x86_64(emitter, "_ssl_capath_key_str", 6, 144);
    // Each ssl boolean option relaxes ONLY its own check, so the options are
    // folded into the flag word: bit0 = verify_peer false (skip the chain
    // check), bit1 = verify_peer_name false (skip the host-name check),
    // bit2 = allow_self_signed true (accept a depth-zero self-signed leaf).
    // An absent option, or a value of an unsupported type, keeps the strict
    // default. Nothing set at all → the plain secure variant; anything set
    // (a relaxation, peer_name, cafile or capath) → the relaxed variant, which
    // applies every option independently like php.
    emit_flag_probe_x86_64(emitter, "_ssl_verify_peer_key_str", 11, 0, 1);
    emit_flag_probe_x86_64(emitter, "_ssl_verify_peer_name_key_str", 16, 0, 2);
    emit_flag_probe_x86_64(emitter, "_ssl_allow_self_signed_key_str", 17, 1, 4);
    emitter.instruction("mov rax, QWORD PTR [rbp - 128]");                      // flag word
    emitter.instruction("or rax, QWORD PTR [rbp - 168]");                       // merge peer_name presence
    emitter.instruction("or rax, QWORD PTR [rbp - 152]");                       // merge cafile presence
    emitter.instruction("or rax, QWORD PTR [rbp - 136]");                       // merge capath presence
    emitter.instruction("jnz __rt_https_open_relaxed_x");                       // any option set → relaxed variant
    abi::emit_load_symbol_to_reg(emitter, "r11", "_elephc_tls_connect_fn", 0);  // secure default variant
    emitter.instruction("jmp __rt_https_open_have_fn_x");                       // continue at target label
    emitter.label("__rt_https_open_relaxed_x");
    abi::emit_load_symbol_to_reg(emitter, "r11", "_elephc_tls_connect_relaxed_fn", 0); // relaxed variant
    emitter.instruction("lea rcx, [rbp - 176]");                                // descriptor pointer → connect arg 3
    emitter.label("__rt_https_open_have_fn_x");

    // -- connect(host, host_len, port, cafile_ptr, cafile_len) — through r9 --
    emitter.instruction("test r11, r11");                                       // missing elephc-tls runtime means HTTPS open fails closed
    emitter.instruction("jz __rt_https_open_fail_x86");                         // return a failed HTTPS stream when no TLS entry is available
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // arg 0 = host pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // arg 1 = host length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // arg 2 = port (rcx/r8/r9 hold the variant's extra args)
    emitter.instruction("call r11");                                            // open the TLS session, rax = handle
    emitter.instruction("cmp rax, 0");                                          // did the TLS handshake fail?
    emitter.instruction("jl __rt_https_open_fail_x86");                         // negative handle means TLS connect failed
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the TLS session handle

    // -- elephc_tls_write(handle, req_ptr, req_len) --
    emitter.instruction("mov rdi, rax");                                        // arg 0 = TLS handle for the write
    emitter.instruction("mov rsi, QWORD PTR [rbp - 40]");                       // arg 1 = request pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // arg 2 = request length
    abi::emit_load_symbol_to_reg(emitter, "r9", "_elephc_tls_write_fn", 0);     // load the elephc_tls_write entry pointer
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // ensure a failed initial TLS write has no response bytes
    emitter.instruction("call r9");                                             // send the HTTP request through TLS
    emitter.instruction("test rax, rax");                                       // check whether request transmission or its deferred handshake failed
    emitter.instruction("js __rt_https_open_read_error_x86");                   // close the failed session while retaining the bridge's cause

    // -- read the whole TLS-decrypted response into _https_resp_buf --
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // accumulated response length = 0
    emitter.label("__rt_https_open_read_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // TLS handle for the read
    io_scratch::HTTPS_RESPONSE.emit_address(emitter, "rsi");                // response buffer base
    emitter.instruction("add rsi, QWORD PTR [rbp - 56]");                       // read past the bytes already buffered
    emitter.instruction(&format!("mov rdx, {}", HTTPS_RESP_BUF_SIZE));          // response buffer capacity
    emitter.instruction("sub rdx, QWORD PTR [rbp - 56]");                       // remaining buffer capacity
    emitter.instruction("cmp rdx, 0");                                          // is the response buffer full?
    emitter.instruction("jle __rt_https_open_read_done_x86");                   // stop when no capacity remains
    abi::emit_load_symbol_to_reg(emitter, "r9", "_elephc_tls_read_fn", 0);      // load the elephc_tls_read entry pointer
    emitter.instruction("call r9");                                             // read more decrypted bytes from the TLS session
    emitter.instruction("cmp rax, 0");                                          // did the read hit EOF or fail?
    emitter.instruction("jl __rt_https_open_read_error_x86");                   // preserve a TLS failure before any response bytes arrive
    emitter.instruction("je __rt_https_open_read_done_x86");                    // finish on a clean TLS EOF
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // reload the accumulated response length
    emitter.instruction("add r10, rax");                                        // advance by the bytes just read
    emitter.instruction("mov QWORD PTR [rbp - 56], r10");                       // store the updated response length
    emitter.instruction("jmp __rt_https_open_read_x86");                        // continue reading the TLS response
    emitter.label("__rt_https_open_read_done_x86");

    // -- elephc_tls_close(handle): send close_notify and drop the session --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // TLS handle for the close
    abi::emit_load_symbol_to_reg(emitter, "r9", "_elephc_tls_close_fn", 0);     // load the elephc_tls_close entry pointer
    emitter.instruction("call r9");                                             // shut the TLS session down cleanly

    // -- scan for the CRLFCRLF that separates headers from the body --
    io_scratch::HTTPS_RESPONSE.emit_address(emitter, "r8");                 // response buffer base
    emitter.instruction("mov r10, QWORD PTR [rbp - 56]");                       // response length
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // body start = 0 when no separator is found
    emitter.instruction("xor rcx, rcx");                                        // response scan index
    emitter.label("__rt_https_open_scan_x86");
    emitter.instruction("lea rax, [rcx + 4]");                                  // index just past a 4-byte separator
    emitter.instruction("cmp rax, r10");                                        // is there room for CRLFCRLF at this index?
    emitter.instruction("jg __rt_https_open_body_x86");                         // no separator found: treat all bytes as body
    emitter.instruction("movzx eax, BYTE PTR [r8 + rcx]");                      // separator byte 0
    emitter.instruction("cmp al, 13");                                          // is it carriage return?
    emitter.instruction("jne __rt_https_open_scan_next_x86");                   // not a separator start
    emitter.instruction("lea rax, [rcx + 1]");                                  // index of separator byte 1
    emitter.instruction("movzx eax, BYTE PTR [r8 + rax]");                      // separator byte 1
    emitter.instruction("cmp al, 10");                                          // is it line feed?
    emitter.instruction("jne __rt_https_open_scan_next_x86");                   // not the separator
    emitter.instruction("lea rax, [rcx + 2]");                                  // index of separator byte 2
    emitter.instruction("movzx eax, BYTE PTR [r8 + rax]");                      // separator byte 2
    emitter.instruction("cmp al, 13");                                          // is it carriage return?
    emitter.instruction("jne __rt_https_open_scan_next_x86");                   // not the separator
    emitter.instruction("lea rax, [rcx + 3]");                                  // index of separator byte 3
    emitter.instruction("movzx eax, BYTE PTR [r8 + rax]");                      // separator byte 3
    emitter.instruction("cmp al, 10");                                          // is it line feed?
    emitter.instruction("jne __rt_https_open_scan_next_x86");                   // not the separator
    emitter.instruction("lea rax, [rcx + 4]");                                  // the body begins just past CRLFCRLF
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // save the body start offset
    emitter.instruction("jmp __rt_https_open_body_x86");                        // headers are stripped
    emitter.label("__rt_https_open_scan_next_x86");
    emitter.instruction("inc rcx");                                             // advance the scan index
    emitter.instruction("jmp __rt_https_open_scan_x86");                        // keep scanning for the separator
    emitter.label("__rt_https_open_body_x86");

    // -- back the body with an anonymous temp file --
    emitter.instruction("call __rt_tmpfile");                                   // create an unlinked temp file, rax = fd
    emitter.instruction("cmp rax, 0");                                          // did tmpfile fail?
    emitter.instruction("jl __rt_https_open_fail_x86");                         // propagate the failure
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // save the temp-file descriptor

    // -- write(temp, body, body length) --
    emitter.instruction("mov rdi, rax");                                        // temp-file descriptor for the write
    io_scratch::HTTPS_RESPONSE.emit_address(emitter, "rsi");                // response buffer base
    emitter.instruction("add rsi, QWORD PTR [rbp - 64]");                       // body pointer = buffer + body start
    emitter.instruction("mov rdx, QWORD PTR [rbp - 56]");                       // response length
    emitter.instruction("sub rdx, QWORD PTR [rbp - 64]");                       // body length = response length - body start
    emitter.instruction("call write");                                          // copy the body into the temp file

    // -- lseek(temp, 0, SEEK_SET): rewind so the stream reads from the start --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 72]");                       // reload the temp-file descriptor
    emitter.instruction("xor esi, esi");                                        // offset = 0
    emitter.instruction("xor edx, edx");                                        // whence = SEEK_SET
    emitter.instruction("call lseek");                                          // rewind the temp file

    emitter.instruction("mov rax, QWORD PTR [rbp - 72]");                       // return the rewound body descriptor
    emitter.instruction("add rsp, 192");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the https:// stream descriptor

    // -- reject a failed handshake while retaining already received response bytes --
    emitter.label("__rt_https_open_read_error_x86");
    emitter.instruction("cmp QWORD PTR [rbp - 56], 0");                         // test whether any response bytes preceded the read error
    emitter.instruction("jne __rt_https_open_read_done_x86");                   // retain received bytes when close_notify is omitted
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // close the TLS session whose first response read failed
    abi::emit_load_symbol_to_reg(emitter, "r9", "_elephc_tls_close_fn", 0);
    emitter.instruction("call r9");                                             // release the failed session while retaining its recorded cause
    emitter.instruction("jmp __rt_https_open_fail_x86");                        // return failure rather than an empty successful response
    emitter.label("__rt_https_open_fail_x86");
    abi::emit_store_imm_to_symbol(emitter, "_stream_error_tls", 0, 1);
    emitter.instruction("mov rax, -1");                                         // -1 signals a failed https:// open
    emitter.instruction("add rsp, 192");                                        // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the failure result
}

/// Emits one boolean `ssl` option probe for the AArch64 dispatcher: when the
/// option `key_sym` (`key_len` bytes) is present and its php truthiness equals
/// `relax_when`, ORs `flag` into the flag word at `[sp, #48]`. An absent or
/// unsupported-type option leaves the flag word alone (strict default).
fn emit_flag_probe_aarch64(
    emitter: &mut Emitter,
    key_sym: &str,
    key_len: usize,
    relax_when: u8,
    flag: u8,
) {
    let skip = format!("__rt_https_open_probe{}_aarch64", flag);
    abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
    emitter.instruction("mov x1, #3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "x2", key_sym);
    emitter.instruction(&format!("mov x3, #{}", key_len));                      // option name length
    emitter.instruction("add x4, sp, #56");                                     // out_addr for the truthiness
    emitter.instruction("bl __rt_get_bool_context_option");                     // x0 = 1 on hit, [sp+56] = 0/1
    emitter.instruction(&format!("cbz x0, {}", skip));                          // absent option keeps the strict default
    emitter.instruction("ldr x9, [sp, #56]");                                   // option truthiness
    emitter.instruction(&format!("cmp x9, #{}", relax_when));                   // does the value request this relaxation?
    emitter.instruction(&format!("b.ne {}", skip));                             // not requested: keep the check on
    emitter.instruction("ldr x10, [sp, #48]");                                  // current flag word
    emitter.instruction(&format!("orr x10, x10, #{}", flag));                   // relax exactly this check
    emitter.instruction("str x10, [sp, #48]");                                  // store the updated flag word
    emitter.label(&skip);
}

/// Emits one string `ssl` option probe for the AArch64 dispatcher: looks up
/// option `key_sym` (`key_len` bytes) and, on a hit, stores its pointer and
/// length in the descriptor at `[sp, #desc_off]` / `[sp, #desc_off + 8]`.
fn emit_string_probe_aarch64(emitter: &mut Emitter, key_sym: &str, key_len: usize, desc_off: usize) {
    abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
    emitter.instruction("mov x1, #3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "x2", key_sym);
    emitter.instruction(&format!("mov x3, #{}", key_len));                      // option name length
    emitter.instruction(&format!("add x4, sp, #{}", desc_off));                 // out_ptr_addr inside the descriptor
    emitter.instruction(&format!("add x5, sp, #{}", desc_off + 8));             // out_len_addr inside the descriptor
    emitter.instruction("bl __rt_get_string_context_option");                   // writes ptr/len only on a hit
}

/// Emits one boolean `ssl` option probe for the x86_64 dispatcher: when the
/// option `key_sym` (`key_len` bytes) is present and its php truthiness equals
/// `relax_when`, ORs `flag` into the flag word at `[rbp - 128]`. An absent or
/// unsupported-type option leaves the flag word alone (strict default).
fn emit_flag_probe_x86_64(
    emitter: &mut Emitter,
    key_sym: &str,
    key_len: usize,
    relax_when: u8,
    flag: u8,
) {
    let skip = format!("__rt_https_open_probe{}_x", flag);
    abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");                   // load runtime data address
    emitter.instruction("mov rsi, 3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "rdx", key_sym);                          // load runtime data address
    emitter.instruction(&format!("mov rcx, {}", key_len));                      // option name length
    emitter.instruction("lea r8, [rbp - 120]");                                 // out_addr for the truthiness
    emitter.instruction("call __rt_get_bool_context_option");                   // rax = 1 on hit, [rbp-120] = 0/1
    emitter.instruction("test rax, rax");                                       // option present?
    emitter.instruction(&format!("jz {}", skip));                               // absent option keeps the strict default
    emitter.instruction(&format!("cmp QWORD PTR [rbp - 120], {}", relax_when)); // does the value request this relaxation?
    emitter.instruction(&format!("jne {}", skip));                              // not requested: keep the check on
    emitter.instruction(&format!("or QWORD PTR [rbp - 128], {}", flag));        // relax exactly this check
    emitter.label(&skip);
}

/// Emits one string `ssl` option probe for the x86_64 dispatcher: looks up
/// option `key_sym` (`key_len` bytes) and, on a hit, stores its pointer and
/// length at `[rbp - desc_off]` / `[rbp - desc_off + 8]` of the descriptor.
fn emit_string_probe_x86_64(emitter: &mut Emitter, key_sym: &str, key_len: usize, desc_off: usize) {
    abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");                   // load runtime data address
    emitter.instruction("mov rsi, 3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "rdx", key_sym);                          // load runtime data address
    emitter.instruction(&format!("mov rcx, {}", key_len));                      // option name length
    emitter.instruction(&format!("lea r8, [rbp - {}]", desc_off));              // out_ptr_addr inside the descriptor
    emitter.instruction(&format!("lea r9, [rbp - {}]", desc_off - 8));          // out_len_addr inside the descriptor
    emitter.instruction("call __rt_get_string_context_option");                 // writes ptr/len only on a hit
}
