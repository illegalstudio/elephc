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
//! - PHP 8.6 `ssl.session_data` selects the session variants when the context
//!   carries the option; the selected bridge's `connect_session` entry installs
//!   the PEM session before the handshake.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Capacity of the `_https_resp_buf` response buffer, in bytes.
const HTTPS_RESP_BUF_SIZE: i64 = 1048576;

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

    // Frame (96 bytes): [0]=tls handle [8]=req ptr [16]=req len
    //                   [24]=response len [32]=body start [40]=temp fd
    //                   [48]=session ptr [56]=session len
    //                   [64]=session present [72]=insecure policy
    //                   [80]=saved x29/x30.
    emitter.instruction("sub sp, sp, #96");                                     // allocate the helper frame plus saved TLS-session state
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("stp x19, x20, [sp, #48]");                             // save the imported session ptr/len
    emitter.instruction("stp x21, x22, [sp, #64]");                             // save the session/insecure flags
    emitter.instruction("mov x21, #0");                                         // no ssl.session_data yet
    emitter.instruction("mov x22, #0");                                         // secure TLS by default
    abi::emit_store_imm_to_symbol(emitter, "_https_early_data_attempted", 0, 0); // no 0-RTT payload yet
    abi::emit_store_imm_to_symbol(emitter, "_https_early_data_status", 0, 0);    // no early-data status yet
    emitter.instruction("str x3, [sp, #8]");                                    // save the HTTP request pointer
    emitter.instruction("str x4, [sp, #16]");                                   // save the HTTP request length

    // -- elephc_tls_connect(host, host_len, port, cafile_ptr, cafile_len) --
    //    Pick the connect variant from the ssl context: ssl.cafile (custom CA
    //    bundle) wins, else ssl.verify_peer = "0" (insecure), else the secure
    //    default. The call always passes the cafile args; the secure/insecure
    //    variants ignore them, so one call site serves all three.
    emitter.instruction("stp x0, x1, [sp, #-16]!");                             // save host_ptr/host_len across the context lookups
    emitter.instruction("str x2, [sp, #-16]!");                                 // save port (16 bytes for stack alignment)
    // -- PHP 8.6 ssl.early_data lookup: shared by the PSK and session connect paths --
    let early_enabled = crate::codegen_support::compile_php_version()
        >= crate::php_version::PhpVersion::Php86;
    if early_enabled {
        emitter.instruction("sub sp, sp, #16");                                 // early-data lookup out slots
        emitter.instruction("str xzr, [sp, #0]");                               // out ptr default
        emitter.instruction("str xzr, [sp, #8]");                               // out len default
        abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
        emitter.instruction("mov x1, #3");                                      // strlen("ssl")
        abi::emit_symbol_address(emitter, "x2", "_ssl_early_data_key_str");
        emitter.instruction("mov x3, #10");                                     // strlen("early_data")
        emitter.instruction("mov x4, sp");                                      // out_ptr_addr
        emitter.instruction("add x5, sp, #8");                                  // out_len_addr
        emitter.instruction("bl __rt_get_string_context_option");               // x0 = 1 on hit
        emitter.instruction("cbz x0, __rt_https_open_no_early_option_aarch64"); // no early-data payload
        emitter.instruction("ldr x9, [sp, #0]");                                // early-data pointer
        abi::emit_store_reg_to_symbol(emitter, "x9", "_https_early_data_ptr", 0); // publish the payload pointer
        emitter.instruction("ldr x9, [sp, #8]");                                // early-data length
        abi::emit_store_reg_to_symbol(emitter, "x9", "_https_early_data_len", 0); // publish the payload length
        abi::emit_store_imm_to_symbol(emitter, "_https_early_data_attempted", 0, 1); // remember that 0-RTT was attempted
        emitter.label("__rt_https_open_no_early_option_aarch64");
        emitter.instruction("add sp, sp, #16");                                 // discard the early-data lookup slots
    }
    // -- PHP 8.6 external PSK: a registered callback bypasses certificate/session options --
    abi::emit_symbol_address(emitter, "x9", "_tls_psk_client_descriptor");
    emitter.instruction("ldr x9, [x9]");                                        // normalized psk_client_cb descriptor
    emitter.instruction("cbz x9, __rt_https_open_no_psk_aarch64");              // no PSK callback → normal TLS option chain
    emitter.instruction("ldr x2, [sp, #0]");                                    // port
    emitter.instruction("ldr x0, [sp, #16]");                                   // host pointer
    emitter.instruction("ldr x1, [sp, #24]");                                   // host length
    abi::emit_load_symbol_to_reg(emitter, "x6", "_https_early_data_ptr", 0);    // early-data pointer
    abi::emit_load_symbol_to_reg(emitter, "x7", "_https_early_data_len", 0);    // early-data length
    abi::emit_symbol_address(emitter, "x9", "_tls_psk_client_descriptor");      // early loads used x9 as scratch
    emitter.instruction("ldr x9, [x9]");                                        // reload the normalized descriptor
    emitter.instruction("mov x3, x9");                                          // descriptor → connect arg 3
    abi::emit_symbol_address(emitter, "x4", "_tls_psk_client_adapter");
    emitter.instruction("ldr x4, [x4]");                                        // adapter → connect arg 4
    emitter.instruction("mov x5, #1");                                          // PSK authenticates; no certificate to verify
    abi::emit_symbol_address(emitter, "x10", "_elephc_tls_connect_psk_fn");
    emitter.instruction("ldr x10, [x10]");                                      // PSK connect entry
    emitter.instruction("cbz x10, __rt_https_open_psk_unavailable_aarch64");    // missing backend → fail closed
    emitter.instruction("blr x10");                                             // open the PSK session
    emitter.instruction("add sp, sp, #32");                                     // discard saved host/port
    emitter.instruction("cmp x0, #0");                                          // did the PSK handshake succeed?
    emitter.instruction("b.lt __rt_https_open_fail");                           // negative handle → TLS failure
    emitter.instruction("b __rt_https_open_connected_aarch64");                 // continue at the shared connected path
    emitter.label("__rt_https_open_psk_unavailable_aarch64");
    emitter.instruction("add sp, sp, #32");                                     // discard saved host/port
    emitter.instruction("b __rt_https_open_fail");                              // no PSK backend → fail closed
    emitter.label("__rt_https_open_no_psk_aarch64");
    emitter.instruction("sub sp, sp, #16");                                     // string-lookup out slots: [sp+0]=ptr, [sp+8]=len
    let session_enabled = crate::codegen_support::compile_php_version()
        >= crate::php_version::PhpVersion::Php86;
    if session_enabled {
        // ssl.session_data lookup — the PHP 8.6 wrapper already converted the
        // Openssl\Session object to its PEM export in the builtin option map.
        // Earlier profiles treat the key as an ordinary unknown option.
        emitter.instruction("str xzr, [sp, #0]");                               // out ptr default
        emitter.instruction("str xzr, [sp, #8]");                               // out len default
        abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
        emitter.instruction("mov x1, #3");                                      // strlen("ssl")
        abi::emit_symbol_address(emitter, "x2", "_ssl_session_data_key_str");
        emitter.instruction("mov x3, #12");                                     // strlen("session_data")
        emitter.instruction("mov x4, sp");                                      // out_ptr_addr
        emitter.instruction("add x5, sp, #8");                                  // out_len_addr
        emitter.instruction("bl __rt_get_string_context_option");               // x0 = 1 on hit
        emitter.instruction("cbz x0, __rt_https_open_no_session_lookup_aarch64"); // no session_data → normal option chain
        emitter.instruction("ldr x19, [sp, #0]");                               // session PEM pointer
        emitter.instruction("ldr x20, [sp, #8]");                               // session PEM length
        emitter.instruction("mov x21, #1");                                     // remember that a session was supplied
        emitter.label("__rt_https_open_no_session_lookup_aarch64");
    }
    // ssl.cafile lookup — a custom CA bundle path
    emitter.instruction("str xzr, [sp, #0]");                                   // out ptr default
    emitter.instruction("str xzr, [sp, #8]");                                   // out len default
    abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
    emitter.instruction("mov x1, #3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "x2", "_ssl_cafile_key_str");
    emitter.instruction("mov x3, #6");                                          // strlen("cafile")
    emitter.instruction("mov x4, sp");                                          // out_ptr_addr
    emitter.instruction("add x5, sp, #8");                                      // out_len_addr
    emitter.instruction("bl __rt_get_string_context_option");                   // x0 = 1 on hit
    emitter.instruction("cbz x0, __rt_https_open_no_cafile_aarch64");           // no cafile → verify_peer dispatch
    emitter.instruction("ldr x3, [sp, #0]");                                    // cafile path ptr → connect arg 3
    emitter.instruction("ldr x4, [sp, #8]");                                    // cafile path len → connect arg 4
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_connect_cafile_fn");
    emitter.instruction("ldr x9, [x9]");                                        // cafile connect variant address
    emitter.instruction("b __rt_https_open_have_fn_aarch64");                   // continue at target label
    emitter.label("__rt_https_open_no_cafile_aarch64");
    // ssl.capath lookup — a directory of CA certificates (checked after cafile)
    emitter.instruction("str xzr, [sp, #0]");                                   // reset out ptr
    emitter.instruction("str xzr, [sp, #8]");                                   // reset out len
    abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
    emitter.instruction("mov x1, #3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "x2", "_ssl_capath_key_str");
    emitter.instruction("mov x3, #6");                                          // strlen("capath")
    emitter.instruction("mov x4, sp");                                          // out_ptr_addr
    emitter.instruction("add x5, sp, #8");                                      // out_len_addr
    emitter.instruction("bl __rt_get_string_context_option");                   // x0 = 1 on hit
    emitter.instruction("cbz x0, __rt_https_open_no_capath_aarch64");           // no capath → verify_peer dispatch
    emitter.instruction("ldr x3, [sp, #0]");                                    // capath dir ptr → connect arg 3
    emitter.instruction("ldr x4, [sp, #8]");                                    // capath dir len → connect arg 4
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_connect_capath_fn");
    emitter.instruction("ldr x9, [x9]");                                        // capath connect variant address
    emitter.instruction("b __rt_https_open_have_fn_aarch64");                   // continue at target label
    emitter.label("__rt_https_open_no_capath_aarch64");
    // ssl.verify_peer = "0" / ssl.allow_self_signed / ssl.verify_peer_name = "0"
    //   → insecure variant (encrypted, peer identity relaxed); else secure default
    emitter.instruction("str xzr, [sp, #0]");                                   // reset out ptr
    emitter.instruction("str xzr, [sp, #8]");                                   // reset out len
    abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
    emitter.instruction("mov x1, #3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "x2", "_ssl_verify_peer_key_str");
    emitter.instruction("mov x3, #11");                                         // strlen("verify_peer")
    emitter.instruction("mov x4, sp");                                          // out_ptr_addr
    emitter.instruction("add x5, sp, #8");                                      // out_len_addr
    emitter.instruction("bl __rt_get_string_context_option");                   // x0 = 1 on hit
    emitter.instruction("cbz x0, __rt_https_open_self_signed_aarch64");         // verify_peer miss → check allow_self_signed
    emitter.instruction("ldr x9, [sp, #0]");                                    // verify_peer string ptr
    emitter.instruction("ldrb w10, [x9]");                                      // first byte
    emitter.instruction("cmp w10, #48");                                        // '0'?
    emitter.instruction("b.eq __rt_https_open_insecure_aarch64");               // "0" → relaxed (insecure) variant
    // ssl.allow_self_signed present (any value) → relaxed peer verification
    emitter.label("__rt_https_open_self_signed_aarch64");
    emitter.instruction("str xzr, [sp, #0]");                                   // reset out ptr
    emitter.instruction("str xzr, [sp, #8]");                                   // reset out len
    abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
    emitter.instruction("mov x1, #3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "x2", "_ssl_allow_self_signed_key_str");
    emitter.instruction("mov x3, #17");                                         // strlen("allow_self_signed")
    emitter.instruction("mov x4, sp");                                          // out_ptr_addr
    emitter.instruction("add x5, sp, #8");                                      // out_len_addr
    emitter.instruction("bl __rt_get_string_context_option");                   // x0 = 1 on hit
    emitter.instruction("cbnz x0, __rt_https_open_insecure_aarch64");           // present → relaxed (insecure) variant
    // ssl.verify_peer_name = "0" → relaxed peer verification
    emitter.instruction("str xzr, [sp, #0]");                                   // reset out ptr
    emitter.instruction("str xzr, [sp, #8]");                                   // reset out len
    abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
    emitter.instruction("mov x1, #3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "x2", "_ssl_verify_peer_name_key_str");
    emitter.instruction("mov x3, #16");                                         // strlen("verify_peer_name")
    emitter.instruction("mov x4, sp");                                          // out_ptr_addr
    emitter.instruction("add x5, sp, #8");                                      // out_len_addr
    emitter.instruction("bl __rt_get_string_context_option");                   // x0 = 1 on hit
    emitter.instruction("cbz x0, __rt_https_open_peer_name_aarch64");           // miss → check peer_name
    emitter.instruction("ldr x9, [sp, #0]");                                    // verify_peer_name string ptr
    emitter.instruction("ldrb w10, [x9]");                                      // first byte
    emitter.instruction("cmp w10, #48");                                        // '0'?
    emitter.instruction("b.eq __rt_https_open_insecure_aarch64");               // "0" → relaxed (insecure) variant
    // ssl.peer_name set → verify the certificate for that name (secure)
    emitter.label("__rt_https_open_peer_name_aarch64");
    emitter.instruction("str xzr, [sp, #0]");                                   // reset out ptr
    emitter.instruction("str xzr, [sp, #8]");                                   // reset out len
    abi::emit_symbol_address(emitter, "x0", "_ssl_key_str");
    emitter.instruction("mov x1, #3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "x2", "_ssl_peer_name_key_str");
    emitter.instruction("mov x3, #9");                                          // strlen("peer_name")
    emitter.instruction("mov x4, sp");                                          // out_ptr_addr
    emitter.instruction("add x5, sp, #8");                                      // out_len_addr
    emitter.instruction("bl __rt_get_string_context_option");                   // x0 = 1 on hit
    emitter.instruction("cbz x0, __rt_https_open_secure_aarch64");              // no peer_name → secure default
    emitter.instruction("ldr x3, [sp, #0]");                                    // peer_name ptr → connect arg 3
    emitter.instruction("ldr x4, [sp, #8]");                                    // peer_name len → connect arg 4
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_connect_peer_name_fn");
    emitter.instruction("ldr x9, [x9]");                                        // peer_name connect variant address
    emitter.instruction("b __rt_https_open_have_fn_aarch64");                   // continue at target label
    emitter.label("__rt_https_open_insecure_aarch64");
    emitter.instruction("mov x22, #1");                                         // remember the insecure TLS policy for a session connect
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_connect_insecure_fn");
    emitter.instruction("ldr x9, [x9]");                                        // insecure variant address
    emitter.instruction("mov x3, #0");                                          // no cafile/capath/peer_name path
    emitter.instruction("mov x4, #0");                                          // no cafile/capath/peer_name path
    emitter.instruction("b __rt_https_open_have_fn_aarch64");                   // continue at target label
    emitter.label("__rt_https_open_secure_aarch64");
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_connect_fn");
    emitter.instruction("ldr x9, [x9]");                                        // secure variant address
    emitter.instruction("mov x3, #0");                                          // no cafile/capath/peer_name path
    emitter.instruction("mov x4, #0");                                          // no cafile/capath/peer_name path
    emitter.label("__rt_https_open_have_fn_aarch64");
    emitter.instruction("cbz x21, __rt_https_open_no_session_aarch64");         // no session_data → keep the normal connect variant
    emitter.instruction("mov x3, x19");                                         // session PEM pointer → connect arg 3
    emitter.instruction("mov x4, x20");                                         // session PEM length → connect arg 4
    emitter.instruction("cbnz x22, __rt_https_open_session_insecure_aarch64");  // insecure session variant
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_connect_session_fn");
    emitter.instruction("ldr x9, [x9]");                                        // secure session connect address
    emitter.instruction("b __rt_https_open_session_selected_aarch64");          // continue with the selected session target
    emitter.label("__rt_https_open_session_insecure_aarch64");
    abi::emit_symbol_address(emitter, "x9", "_elephc_tls_connect_session_insecure_fn");
    emitter.instruction("ldr x9, [x9]");                                        // insecure session connect address
    emitter.label("__rt_https_open_session_selected_aarch64");
    emitter.label("__rt_https_open_no_session_aarch64");
    emitter.instruction("add sp, sp, #16");                                     // discard the string-lookup out slots
    emitter.instruction("ldr x2, [sp], #16");                                   // restore port
    emitter.instruction("ldp x0, x1, [sp], #16");                               // restore host_ptr/host_len
    emitter.instruction("cbz x9, __rt_https_open_fail");                        // missing elephc-tls runtime means HTTPS open fails closed
    emitter.instruction("str x9, [sp, #40]");                                   // preserve the selected connect target across early loads
    abi::emit_load_symbol_to_reg(emitter, "x5", "_https_early_data_ptr", 0);    // early-data pointer (session variants)
    abi::emit_load_symbol_to_reg(emitter, "x6", "_https_early_data_len", 0);    // early-data length (session variants)
    emitter.instruction("ldr x9, [sp, #40]");                                   // restore the connect target (the loads used x9 as scratch)
    emitter.instruction("blr x9");                                              // open the TLS session, x0 = handle
    emitter.instruction("cmp x0, #0");                                          // did the TLS handshake fail?
    emitter.instruction("b.lt __rt_https_open_fail");                           // negative handle means TLS connect failed
    emitter.label("__rt_https_open_connected_aarch64");
    emitter.instruction("str x0, [sp, #0]");                                    // save the TLS session handle
    abi::emit_load_symbol_to_reg(emitter, "x9", "_elephc_tls_early_data_status_fn", 0); // status entry
    emitter.instruction("cbz x9, __rt_https_open_no_early_status_aarch64");     // no status backend
    emitter.instruction("blr x9");                                              // x0 = SSL_get_early_data_status
    emitter.instruction("add x0, x0, #1");                                      // map 0/1/2 to the 1/2/3 flag encoding
    abi::emit_store_reg_to_symbol(emitter, "x0", "_https_early_data_status", 0); // remember the status for metadata
    emitter.label("__rt_https_open_no_early_status_aarch64");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the TLS handle for the request write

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
    abi::emit_symbol_address(emitter, "x1", "_https_resp_buf");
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
    abi::emit_symbol_address(emitter, "x4", "_https_resp_buf");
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
    abi::emit_load_symbol_to_reg(emitter, "x9", "_https_early_data_attempted", 0); // was 0-RTT attempted?
    emitter.instruction("cbz x9, __rt_https_open_no_early_flag_aarch64");       // no: leave the fd unmarked
    emitter.instruction(&format!("mov x10, #{}", crate::codegen_support::runtime::FD_TABLE_SLOTS)); // fd table capacity
    emitter.instruction("cmp x0, x10");                                         // is the temp fd inside the table?
    emitter.instruction("b.hs __rt_https_open_no_early_flag_aarch64");          // out of range: leave it unmarked
    abi::emit_symbol_address(emitter, "x11", "_https_early_data_flags");
    abi::emit_load_symbol_to_reg(emitter, "x12", "_https_early_data_status", 0);
    emitter.instruction("strb w12, [x11, x0]");                                 // publish the early-data status for this fd
    emitter.label("__rt_https_open_no_early_flag_aarch64");
    emitter.instruction("ldr x0, [sp, #40]");                                   // reload the temp-file descriptor for the write

    // -- write(temp, body, body length) --
    abi::emit_symbol_address(emitter, "x1", "_https_resp_buf");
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
    emitter.instruction("ldp x21, x22, [sp, #64]");                             // restore the session/insecure flags
    emitter.instruction("ldp x19, x20, [sp, #48]");                             // restore the session ptr/len
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame plus saved TLS-session state
    emitter.instruction("ret");                                                 // return the https:// stream descriptor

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
    emitter.instruction("ldp x21, x22, [sp, #64]");                             // restore the session/insecure flags
    emitter.instruction("ldp x19, x20, [sp, #48]");                             // restore the session ptr/len
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release the helper frame plus saved TLS-session state
    emitter.instruction("ret");                                                 // return the failure result
}

/// Emits the Linux x86_64 stream runtime helper for https.
fn emit_https_linux_x86_64(emitter: &mut Emitter) {
    let early_enabled = crate::codegen_support::compile_php_version()
        >= crate::php_version::PhpVersion::Php86;
    emitter.blank();
    emitter.comment("--- runtime: https_open ---");
    emitter.label_global("__rt_https_open");

    // Frame (rbp-relative): [-8]=tls handle [-16]=host ptr [-24]=host len
    //                       [-32]=port [-40]=req ptr [-48]=req len
    //                       [-56]=response len [-64]=body start [-72]=temp fd
    //                       [-80/-88]=lookup out slots
    //                       [-96]=session present [-104]=insecure policy
    //                       [-112]=session ptr [-120]=session len.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 128");                                        // reserve the helper spill slots plus TLS-session state
    emitter.instruction("mov QWORD PTR [rbp - 16], rdi");                       // save the host pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rsi");                       // save the host length
    emitter.instruction("mov QWORD PTR [rbp - 32], rdx");                       // save the port number
    emitter.instruction("mov QWORD PTR [rbp - 40], rcx");                       // save the request pointer
    emitter.instruction("mov QWORD PTR [rbp - 48], r8");                        // save the request length
    abi::emit_store_imm_to_symbol(emitter, "_https_early_data_attempted", 0, 0); // no 0-RTT payload yet
    abi::emit_store_imm_to_symbol(emitter, "_https_early_data_status", 0, 0);    // no early-data status yet
    abi::emit_store_imm_to_symbol(emitter, "_https_early_data_ptr", 0, 0);       // no early-data payload
    abi::emit_store_imm_to_symbol(emitter, "_https_early_data_len", 0, 0);       // no early-data length
    if early_enabled {
        emitter.instruction("mov QWORD PTR [rbp - 80], 0");                     // early-data out ptr default
        emitter.instruction("mov QWORD PTR [rbp - 88], 0");                     // early-data out len default
        abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");               // wrapper key
        emitter.instruction("mov rsi, 3");                                      // strlen("ssl")
        abi::emit_symbol_address(emitter, "rdx", "_ssl_early_data_key_str");    // option key
        emitter.instruction("mov rcx, 10");                                     // strlen("early_data")
        emitter.instruction("lea r8, [rbp - 80]");                              // out_ptr_addr
        emitter.instruction("lea r9, [rbp - 88]");                              // out_len_addr
        emitter.instruction("call __rt_get_string_context_option");             // rax = 1 on hit
        emitter.instruction("test rax, rax");                                   // early-data payload present?
        emitter.instruction("jz __rt_https_open_no_early_option_x");            // no 0-RTT payload
        emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                   // early-data pointer
        abi::emit_store_reg_to_symbol(emitter, "rax", "_https_early_data_ptr", 0); // publish the payload pointer
        emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                   // early-data length
        abi::emit_store_reg_to_symbol(emitter, "rax", "_https_early_data_len", 0); // publish the payload length
        abi::emit_store_imm_to_symbol(emitter, "_https_early_data_attempted", 0, 1); // remember that 0-RTT was attempted
        emitter.label("__rt_https_open_no_early_option_x");
    }
    // -- PHP 8.6 external PSK: a registered callback bypasses certificate/session options --
    abi::emit_load_symbol_to_reg(emitter, "r10", "_tls_psk_client_descriptor", 0); // normalized psk_client_cb descriptor
    emitter.instruction("test r10, r10");                                       // callback registered?
    emitter.instruction("jz __rt_https_open_no_psk_x");                         // no PSK callback → normal TLS option chain
    emitter.instruction("mov QWORD PTR [rbp - 112], r10");                      // preserve the descriptor
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_tls_connect_psk_fn", 0); // PSK connect entry
    emitter.instruction("test r10, r10");                                       // backend present?
    emitter.instruction("jz __rt_https_open_fail_x86");                         // missing backend → fail closed
    emitter.instruction("mov rcx, QWORD PTR [rbp - 112]");                      // descriptor → connect arg 4
    abi::emit_load_symbol_to_reg(emitter, "r8", "_tls_psk_client_adapter", 0);  // adapter → connect arg 5
    emitter.instruction("mov r9, 1");                                           // PSK authenticates; no certificate to verify
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // host pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // host length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // port
    abi::emit_load_symbol_to_reg(emitter, "r11", "_https_early_data_len", 0);   // early-data length
    emitter.instruction("push r11");                                            // arg 8 = early-data length
    abi::emit_load_symbol_to_reg(emitter, "r11", "_https_early_data_ptr", 0);   // early-data pointer
    emitter.instruction("push r11");                                            // arg 7 = early-data pointer
    emitter.instruction("call r10");                                            // open the PSK session
    emitter.instruction("add rsp, 16");                                         // drop the two stack arguments
    emitter.instruction("jmp __rt_https_open_connected_check_x86");             // continue at the shared connected path
    emitter.label("__rt_https_open_no_psk_x");
    emitter.instruction("mov QWORD PTR [rbp - 96], 0");                         // no ssl.session_data yet
    emitter.instruction("mov QWORD PTR [rbp - 104], 0");                        // secure TLS by default

    // -- pick the connect fn from the ssl context: cafile, else verify_peer --
    //    The call always passes cafile args (rcx/r8); the secure/insecure
    //    variants ignore them, so one call site serves all three.
    let session_enabled = crate::codegen_support::compile_php_version()
        >= crate::php_version::PhpVersion::Php86;
    if session_enabled {
        // ssl.session_data lookup — the PHP 8.6 wrapper already converted the
        // Openssl\Session object to its PEM export in the builtin option map.
        // Earlier profiles treat the key as an ordinary unknown option.
        emitter.instruction("mov QWORD PTR [rbp - 80], 0");                     // string-lookup out ptr default
        emitter.instruction("mov QWORD PTR [rbp - 88], 0");                     // string-lookup out len default
        abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");               // load runtime data address
        emitter.instruction("mov rsi, 3");                                      // strlen("ssl")
        abi::emit_symbol_address(emitter, "rdx", "_ssl_session_data_key_str");  // load runtime data address
        emitter.instruction("mov rcx, 12");                                     // strlen("session_data")
        emitter.instruction("lea r8, [rbp - 80]");                              // out_ptr_addr
        emitter.instruction("lea r9, [rbp - 88]");                              // out_len_addr
        emitter.instruction("call __rt_get_string_context_option");             // rax = 1 on hit
        emitter.instruction("test rax, rax");                                   // check whether session_data was found
        emitter.instruction("jz __rt_https_open_no_session_lookup_x");          // no session_data → normal option chain
        emitter.instruction("mov rax, QWORD PTR [rbp - 80]");                   // session PEM pointer
        emitter.instruction("mov QWORD PTR [rbp - 112], rax");                  // save the session pointer
        emitter.instruction("mov rax, QWORD PTR [rbp - 88]");                   // session PEM length
        emitter.instruction("mov QWORD PTR [rbp - 120], rax");                  // save the session length
        emitter.instruction("mov QWORD PTR [rbp - 96], 1");                     // remember that a session was supplied
        emitter.label("__rt_https_open_no_session_lookup_x");
    }
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // string-lookup out ptr default
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // string-lookup out len default
    abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");                   // load runtime data address
    emitter.instruction("mov rsi, 3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "rdx", "_ssl_cafile_key_str");            // load runtime data address
    emitter.instruction("mov rcx, 6");                                          // strlen("cafile")
    emitter.instruction("lea r8, [rbp - 80]");                                  // out_ptr_addr
    emitter.instruction("lea r9, [rbp - 88]");                                  // out_len_addr
    emitter.instruction("call __rt_get_string_context_option");                 // rax = 1 on hit
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_https_open_no_cafile_x");                      // no cafile → verify_peer dispatch
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_tls_connect_cafile_fn", 0); // cafile connect variant
    emitter.instruction("mov rcx, QWORD PTR [rbp - 80]");                       // cafile path ptr → connect arg rcx
    emitter.instruction("mov r8, QWORD PTR [rbp - 88]");                        // cafile path len → connect arg r8
    emitter.instruction("jmp __rt_https_open_have_fn_x");                       // continue at target label
    emitter.label("__rt_https_open_no_cafile_x");
    // ssl.capath lookup — a directory of CA certificates (checked after cafile)
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // reset out ptr
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // reset out len
    abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");                   // load runtime data address
    emitter.instruction("mov rsi, 3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "rdx", "_ssl_capath_key_str");            // load runtime data address
    emitter.instruction("mov rcx, 6");                                          // strlen("capath")
    emitter.instruction("lea r8, [rbp - 80]");                                  // out_ptr_addr
    emitter.instruction("lea r9, [rbp - 88]");                                  // out_len_addr
    emitter.instruction("call __rt_get_string_context_option");                 // rax = 1 on hit
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_https_open_no_capath_x");                      // no capath → verify_peer dispatch
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_tls_connect_capath_fn", 0); // capath connect variant
    emitter.instruction("mov rcx, QWORD PTR [rbp - 80]");                       // capath dir ptr → connect arg rcx
    emitter.instruction("mov r8, QWORD PTR [rbp - 88]");                        // capath dir len → connect arg r8
    emitter.instruction("jmp __rt_https_open_have_fn_x");                       // continue at target label
    emitter.label("__rt_https_open_no_capath_x");
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // reset out ptr
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // reset out len
    abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");                   // load runtime data address
    emitter.instruction("mov rsi, 3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "rdx", "_ssl_verify_peer_key_str");       // load runtime data address
    emitter.instruction("mov rcx, 11");                                         // strlen("verify_peer")
    emitter.instruction("lea r8, [rbp - 80]");                                  // out_ptr_addr
    emitter.instruction("lea r9, [rbp - 88]");                                  // out_len_addr
    emitter.instruction("call __rt_get_string_context_option");                 // rax = 1 on hit
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_https_open_self_signed_x");                    // verify_peer miss → check allow_self_signed
    emitter.instruction("mov rcx, QWORD PTR [rbp - 80]");                       // verify_peer ptr
    emitter.instruction("movzx eax, BYTE PTR [rcx]");                           // first byte of value
    emitter.instruction("cmp al, 48");                                          // '0'?
    emitter.instruction("je __rt_https_open_insecure_x");                       // "0" → relaxed (insecure) variant
    // ssl.allow_self_signed present (any value) → relaxed peer verification
    emitter.label("__rt_https_open_self_signed_x");
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // reset out ptr
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // reset out len
    abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");                   // load runtime data address
    emitter.instruction("mov rsi, 3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "rdx", "_ssl_allow_self_signed_key_str"); // load runtime data address
    emitter.instruction("mov rcx, 17");                                         // strlen("allow_self_signed")
    emitter.instruction("lea r8, [rbp - 80]");                                  // out_ptr_addr
    emitter.instruction("lea r9, [rbp - 88]");                                  // out_len_addr
    emitter.instruction("call __rt_get_string_context_option");                 // rax = 1 on hit
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jnz __rt_https_open_insecure_x");                      // present → relaxed (insecure) variant
    // ssl.verify_peer_name = "0" → relaxed peer verification
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // reset out ptr
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // reset out len
    abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");                   // load runtime data address
    emitter.instruction("mov rsi, 3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "rdx", "_ssl_verify_peer_name_key_str");  // load runtime data address
    emitter.instruction("mov rcx, 16");                                         // strlen("verify_peer_name")
    emitter.instruction("lea r8, [rbp - 80]");                                  // out_ptr_addr
    emitter.instruction("lea r9, [rbp - 88]");                                  // out_len_addr
    emitter.instruction("call __rt_get_string_context_option");                 // rax = 1 on hit
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_https_open_peer_name_x");                      // miss → check peer_name
    emitter.instruction("mov rcx, QWORD PTR [rbp - 80]");                       // verify_peer_name ptr
    emitter.instruction("movzx eax, BYTE PTR [rcx]");                           // first byte of value
    emitter.instruction("cmp al, 48");                                          // '0'?
    emitter.instruction("je __rt_https_open_insecure_x");                       // "0" → relaxed (insecure) variant
    // ssl.peer_name set → verify the certificate for that name (secure)
    emitter.label("__rt_https_open_peer_name_x");
    emitter.instruction("mov QWORD PTR [rbp - 80], 0");                         // reset out ptr
    emitter.instruction("mov QWORD PTR [rbp - 88], 0");                         // reset out len
    abi::emit_symbol_address(emitter, "rdi", "_ssl_key_str");                   // load runtime data address
    emitter.instruction("mov rsi, 3");                                          // strlen("ssl")
    abi::emit_symbol_address(emitter, "rdx", "_ssl_peer_name_key_str");         // load runtime data address
    emitter.instruction("mov rcx, 9");                                          // strlen("peer_name")
    emitter.instruction("lea r8, [rbp - 80]");                                  // out_ptr_addr
    emitter.instruction("lea r9, [rbp - 88]");                                  // out_len_addr
    emitter.instruction("call __rt_get_string_context_option");                 // rax = 1 on hit
    emitter.instruction("test rax, rax");                                       // check whether the runtime value is zero
    emitter.instruction("jz __rt_https_open_secure_x");                         // no peer_name → secure default
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_tls_connect_peer_name_fn", 0); // peer_name connect variant
    emitter.instruction("mov rcx, QWORD PTR [rbp - 80]");                       // peer_name ptr → connect arg rcx
    emitter.instruction("mov r8, QWORD PTR [rbp - 88]");                        // peer_name len → connect arg r8
    emitter.instruction("jmp __rt_https_open_have_fn_x");                       // rcx/r8 already hold the peer_name path
    emitter.label("__rt_https_open_insecure_x");
    emitter.instruction("mov QWORD PTR [rbp - 104], 1");                        // remember the insecure TLS policy
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_tls_connect_insecure_fn", 0); // relaxed (insecure) variant
    emitter.instruction("xor ecx, ecx");                                        // no cafile/capath/peer_name path
    emitter.instruction("xor r8d, r8d");                                        // no cafile/capath/peer_name path
    emitter.instruction("jmp __rt_https_open_have_fn_x");                       // continue at target label
    emitter.label("__rt_https_open_secure_x");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_tls_connect_fn", 0);   // secure default variant
    emitter.instruction("xor ecx, ecx");                                        // no cafile/capath/peer_name path
    emitter.instruction("xor r8d, r8d");                                        // no cafile/capath/peer_name path
    emitter.label("__rt_https_open_have_fn_x");
    emitter.instruction("cmp QWORD PTR [rbp - 96], 0");                         // was ssl.session_data supplied?
    emitter.instruction("je __rt_https_open_no_session_x");                     // no session → keep the normal connect variant
    emitter.instruction("mov rcx, QWORD PTR [rbp - 112]");                      // session PEM pointer → connect arg rcx
    emitter.instruction("mov r8, QWORD PTR [rbp - 120]");                       // session PEM length → connect arg r8
    emitter.instruction("cmp QWORD PTR [rbp - 104], 0");                        // insecure policy?
    emitter.instruction("je __rt_https_open_session_secure_x");                 // secure session variant
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_tls_connect_session_insecure_fn", 0); // insecure session connect
    emitter.instruction("jmp __rt_https_open_session_selected_x");              // continue with the selected session target
    emitter.label("__rt_https_open_session_secure_x");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_tls_connect_session_fn", 0); // secure session connect
    emitter.label("__rt_https_open_session_selected_x");
    emitter.label("__rt_https_open_no_session_x");

    // -- connect(host, host_len, port, cafile_ptr, cafile_len) — through r9 --
    emitter.instruction("test r10, r10");                                       // missing elephc-tls runtime means HTTPS open fails closed
    emitter.instruction("jz __rt_https_open_fail_x86");                         // return a failed HTTPS stream when no TLS entry is available
    emitter.instruction("mov rdi, QWORD PTR [rbp - 16]");                       // arg 0 = host pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // arg 1 = host length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // arg 2 = port (rcx/r8 hold cafile args)
    abi::emit_load_symbol_to_reg(emitter, "r11", "_https_early_data_len", 0);   // early-data length
    emitter.instruction("push 0");                                              // padding keeps the stack 16-byte aligned
    emitter.instruction("push r11");                                            // arg 7 = early-data length
    abi::emit_load_symbol_to_reg(emitter, "r9", "_https_early_data_ptr", 0);    // early-data pointer
    emitter.instruction("call r10");                                            // open the TLS session, rax = handle
    emitter.instruction("add rsp, 16");                                         // drop the extra stack arguments
    emitter.label("__rt_https_open_connected_check_x86");
    emitter.instruction("cmp rax, 0");                                          // did the TLS handshake fail?
    emitter.instruction("jl __rt_https_open_fail_x86");                         // negative handle means TLS connect failed
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the TLS session handle
    abi::emit_load_symbol_to_reg(emitter, "r10", "_elephc_tls_early_data_status_fn", 0); // status entry
    emitter.instruction("test r10, r10");                                       // status backend present?
    emitter.instruction("jz __rt_https_open_no_early_status_x");                // no: leave the status at 0
    emitter.instruction("mov rdi, rax");                                        // TLS handle for SSL_get_early_data_status
    emitter.instruction("call r10");                                            // rax = 0/1/2
    emitter.instruction("add rax, 1");                                          // map to the 1/2/3 flag encoding
    abi::emit_store_reg_to_symbol(emitter, "rax", "_https_early_data_status", 0); // remember the status for metadata
    emitter.label("__rt_https_open_no_early_status_x");

    // -- elephc_tls_write(handle, req_ptr, req_len) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // arg 0 = TLS handle for the write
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
    abi::emit_symbol_address(emitter, "rsi", "_https_resp_buf");                // response buffer base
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
    abi::emit_symbol_address(emitter, "r8", "_https_resp_buf");                 // response buffer base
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
    abi::emit_load_symbol_to_reg(emitter, "r10", "_https_early_data_attempted", 0); // was 0-RTT attempted?
    emitter.instruction("test r10, r10");                                       // no: leave the fd unmarked
    emitter.instruction("jz __rt_https_open_no_early_flag_x");                  // skip the status publication
    emitter.instruction(&format!("mov r11, {}", crate::codegen_support::runtime::FD_TABLE_SLOTS)); // fd table capacity
    emitter.instruction("cmp rax, r11");                                        // is the temp fd inside the table?
    emitter.instruction("jae __rt_https_open_no_early_flag_x");                 // out of range: leave it unmarked
    abi::emit_symbol_address(emitter, "r10", "_https_early_data_flags");        // status table base
    abi::emit_load_symbol_to_reg(emitter, "r11", "_https_early_data_status", 0); // 1/2/3 status
    emitter.instruction("mov BYTE PTR [r10 + rax], r11b");                      // publish the status for this fd
    emitter.label("__rt_https_open_no_early_flag_x");

    // -- write(temp, body, body length) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 72]");                       // temp-file descriptor for the write
    abi::emit_symbol_address(emitter, "rsi", "_https_resp_buf");                // response buffer base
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
    emitter.instruction("add rsp, 128");                                        // release the helper frame plus TLS-session state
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
    emitter.instruction("add rsp, 128");                                        // release the helper frame plus TLS-session state
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the failure result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Target;

    /// The session lookup is emitted only for the PHP 8.6 profile, so an older
    /// profile keeps treating `session_data` as an unknown ordinary option.
    #[test]
    fn https_session_lookup_is_php86_only() {
        let profile = crate::codegen_support::compile_php_version();
        let targets = [
            Target::new(crate::codegen_support::platform::Platform::MacOS, Arch::AArch64),
            Target::new(crate::codegen_support::platform::Platform::Linux, Arch::X86_64),
        ];
        crate::codegen_support::set_compile_profile(
            crate::php_version::PhpVersion::Php86,
            false,
        );
        for target in targets {
            let mut emitter = Emitter::new(target);
            emit_https(&mut emitter);
            assert!(
                emitter.output().contains("_ssl_session_data_key_str"),
                "{target:?}: PHP 8.6 must read ssl.session_data"
            );
        }
        crate::codegen_support::set_compile_profile(
            crate::php_version::PhpVersion::Php85,
            false,
        );
        for target in targets {
            let mut emitter = Emitter::new(target);
            emit_https(&mut emitter);
            assert!(
                !emitter.output().contains("_ssl_session_data_key_str"),
                "{target:?}: PHP 8.5 must ignore ssl.session_data"
            );
        }
        crate::codegen_support::set_compile_profile(profile, false);
    }

    /// Every supported target emits the PHP 8.6 session lookup and both session
    /// connect dispatch paths when it emits the shared HTTPS runtime helper.
    #[test]
    fn https_session_wiring_is_emitted_for_every_supported_target() {
        let profile = crate::codegen_support::compile_php_version();
        crate::codegen_support::set_compile_profile(
            crate::php_version::PhpVersion::Php86,
            false,
        );
        for name in [
            "macos-aarch64",
            "ios-arm64",
            "ios-sim-arm64",
            "linux-aarch64",
            "linux-x86_64",
        ] {
            let target = Target::parse(name).unwrap();
            let mut emitter = Emitter::new(target);
            emit_https(&mut emitter);
            let asm = emitter.output();
            for needle in [
                "_ssl_session_data_key_str",
                "_elephc_tls_connect_session_fn",
                "_elephc_tls_connect_session_insecure_fn",
                "_tls_psk_client_descriptor",
                "_tls_psk_client_adapter",
                "_elephc_tls_connect_psk_fn",
            ] {
                assert!(asm.contains(needle), "{name}: missing {needle}");
            }
        }
        crate::codegen_support::set_compile_profile(profile, false);
    }
}
