//! Purpose:
//! Emits `__rt_http_open_url`, the dynamic `http://` opener shared by the non-literal `fopen()`
//! and the non-literal `file_get_contents()` URL dispatchers.
//!
//! Called from:
//! - `__rt_fopen` (runtime/io/fopen.rs) when the path spells `http://` (any case of the scheme).
//! - `__rt_file_get_contents_maybe_url` (runtime/io/file_get_contents_url.rs).
//!
//! Key details:
//! - Input is the URL string (x1/x2 on AArch64, rax/rdx on x86_64). The helper splits the
//!   authority and path (a missing path is `/`), drops userinfo, builds `tcp://host[:port]` (default
//!   port 80), builds the request with the active context's options, and opens it with
//!   `__rt_http_open`. It returns the response-body descriptor, or -1 on any failure.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

/// Emits `__rt_http_open_url` for the active target.
pub fn emit_http_open_url(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_http_open_url_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: http_open_url ---");
    emitter.label_global("__rt_http_open_url");
    // Frame: [0]=url ptr [8]=url len [16]=host ptr [24]=host len
    //        [32]=path ptr [40]=path len [48]=addr len [80]=x29/x30.
    emitter.instruction("sub sp, sp, #96");                                     // allocate the helper frame
    emitter.instruction("stp x29, x30, [sp, #80]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #80");                                    // establish the helper frame pointer
    emitter.instruction("str x1, [sp, #0]");                                    // save URL pointer
    emitter.instruction("str x2, [sp, #8]");                                    // save URL length

    // -- split authority/path; a missing path defaults to "/" --
    emitter.instruction("mov x11, #7");                                         // scan index starts after "http://"
    emitter.label("__rt_fgc_url_http_slash_scan");
    emitter.instruction("cmp x11, x2");                                         // reached the URL end while scanning for path?
    emitter.instruction("b.ge __rt_fgc_url_http_no_path");                      // no slash: synthesize "/"
    emitter.instruction("ldrb w12, [x1, x11]");                                 // current URL byte
    emitter.instruction("cmp w12, #0x2f");                                      // slash starts the path?
    emitter.instruction("b.eq __rt_fgc_url_http_have_path");                    // path starts at this slash
    emitter.instruction("add x11, x11, #1");                                    // advance the scan index
    emitter.instruction("b __rt_fgc_url_http_slash_scan");                      // keep scanning for path
    emitter.label("__rt_fgc_url_http_no_path");
    abi::emit_symbol_address(emitter, "x12", "_fgc_url_slash");
    emitter.instruction("str x12, [sp, #32]");                                  // path pointer = "/"
    emitter.instruction("mov x12, #1");                                         // path length = 1
    emitter.instruction("str x12, [sp, #40]");                                  // save synthesized path length
    emitter.instruction("ldr x11, [sp, #8]");                                   // authority end = URL length
    emitter.instruction("b __rt_fgc_url_http_after_path");                      // continue with authority parsing
    emitter.label("__rt_fgc_url_http_have_path");
    emitter.instruction("add x12, x1, x11");                                    // path pointer = URL + slash index
    emitter.instruction("str x12, [sp, #32]");                                  // save path pointer
    emitter.instruction("sub x12, x2, x11");                                    // path length = URL length - slash index
    emitter.instruction("str x12, [sp, #40]");                                  // save path length
    emitter.label("__rt_fgc_url_http_after_path");

    // -- drop userinfo by selecting bytes after the last '@' before the path --
    emitter.instruction("mov x13, #7");                                         // host start index
    emitter.instruction("mov x14, #7");                                         // userinfo scan index
    emitter.label("__rt_fgc_url_http_userinfo_scan");
    emitter.instruction("cmp x14, x11");                                        // reached authority end?
    emitter.instruction("b.ge __rt_fgc_url_http_userinfo_done");                // host start is final
    emitter.instruction("ldrb w12, [x1, x14]");                                 // authority byte
    emitter.instruction("cmp w12, #0x40");                                      // '@' userinfo separator?
    emitter.instruction("b.ne __rt_fgc_url_http_userinfo_next");                // not userinfo separator
    emitter.instruction("add x13, x14, #1");                                    // host starts after the separator
    emitter.label("__rt_fgc_url_http_userinfo_next");
    emitter.instruction("add x14, x14, #1");                                    // advance authority scan
    emitter.instruction("b __rt_fgc_url_http_userinfo_scan");                   // keep scanning authority
    emitter.label("__rt_fgc_url_http_userinfo_done");
    emitter.instruction("sub x14, x11, x13");                                   // host/header length
    emitter.instruction("cmp x14, #0");                                         // empty authority after userinfo?
    emitter.instruction("b.le __rt_http_open_url_fail");                         // empty host is an invalid URL
    emitter.instruction("add x12, x1, x13");                                    // host pointer inside original URL
    emitter.instruction("str x12, [sp, #16]");                                  // save host/header pointer
    emitter.instruction("str x14, [sp, #24]");                                  // save host/header length

    // -- build tcp://host[:port] in _fgc_url_addr, adding :80 when absent --
    abi::emit_symbol_address(emitter, "x9", "_fgc_url_addr");
    abi::emit_symbol_address(emitter, "x10", "_ftp_tcp_prefix");
    emitter.instruction("mov x15, #0");                                         // address write index
    emitter.label("__rt_fgc_url_http_tcp_prefix");
    emitter.instruction("cmp x15, #6");                                         // copied "tcp://" yet?
    emitter.instruction("b.ge __rt_fgc_url_http_tcp_prefix_done");              // prefix copied
    emitter.instruction("ldrb w12, [x10, x15]");                                // prefix byte
    emitter.instruction("strb w12, [x9, x15]");                                 // store prefix byte
    emitter.instruction("add x15, x15, #1");                                    // advance address write index
    emitter.instruction("b __rt_fgc_url_http_tcp_prefix");                      // copy the next prefix byte
    emitter.label("__rt_fgc_url_http_tcp_prefix_done");
    emitter.instruction("mov x16, #0");                                         // host copy index
    emitter.instruction("mov x17, #0");                                         // has explicit port? 0/1
    emitter.label("__rt_fgc_url_http_host_copy");
    emitter.instruction("cmp x16, x14");                                        // copied all host/header bytes?
    emitter.instruction("b.ge __rt_fgc_url_http_host_done");                    // host copy complete
    emitter.instruction("ldrb w12, [x1, x13]");                                 // next host byte
    emitter.instruction("cmp w12, #0x3a");                                      // ':' means an explicit port is present
    emitter.instruction("b.ne __rt_fgc_url_http_no_port");                      // leave the explicit-port flag unchanged otherwise
    emitter.instruction("mov x17, #1");                                         // remember that the authority already has a port
    emitter.label("__rt_fgc_url_http_no_port");
    emitter.instruction("strb w12, [x9, x15]");                                 // append host byte to the TCP address
    emitter.instruction("add x13, x13, #1");                                    // advance host source index
    emitter.instruction("add x16, x16, #1");                                    // advance host copy index
    emitter.instruction("add x15, x15, #1");                                    // advance address write index
    emitter.instruction("b __rt_fgc_url_http_host_copy");                       // copy the next host byte
    emitter.label("__rt_fgc_url_http_host_done");
    emitter.instruction("cbnz x17, __rt_fgc_url_http_addr_done");               // explicit port: do not append default :80
    emitter.instruction("mov w12, #0x3a");                                      // ':'
    emitter.instruction("strb w12, [x9, x15]");                                 // append ':'
    emitter.instruction("add x15, x15, #1");                                    // advance address write index
    emitter.instruction("mov w12, #0x38");                                      // '8'
    emitter.instruction("strb w12, [x9, x15]");                                 // append '8'
    emitter.instruction("add x15, x15, #1");                                    // advance address write index
    emitter.instruction("mov w12, #0x30");                                      // '0'
    emitter.instruction("strb w12, [x9, x15]");                                 // append '0'
    emitter.instruction("add x15, x15, #1");                                    // advance address write index
    emitter.label("__rt_fgc_url_http_addr_done");
    emitter.instruction("str x15, [sp, #48]");                                  // save TCP address length

    // -- build the HTTP request then open the wrapper fd --
    emitter.instruction("ldr x0, [sp, #16]");                                   // host/header pointer
    emitter.instruction("ldr x1, [sp, #24]");                                   // host/header length
    emitter.instruction("ldr x2, [sp, #32]");                                   // path pointer
    emitter.instruction("ldr x3, [sp, #40]");                                   // path length
    emitter.instruction("bl __rt_http_build_request");                          // build request into _http_req_scratch, returning length
    emitter.instruction("mov x3, x0");                                          // request length for __rt_http_open
    abi::emit_symbol_address(emitter, "x0", "_fgc_url_addr");
    emitter.instruction("ldr x1, [sp, #48]");                                   // TCP address length
    abi::emit_symbol_address(emitter, "x2", "_http_req_scratch");
    emitter.instruction("bl __rt_http_open");                                   // open HTTP response-body fd
    emitter.instruction("cmp x0, #0");                                          // did the URL open fail?
    emitter.instruction("b.lt __rt_http_open_url_fail");                         // failed open returns PHP false
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release helper frame
    emitter.instruction("ret");                                                 // x0 = response-body fd

    emitter.label("__rt_http_open_url_fail");
    emitter.instruction("mov x0, #-1");                                         // invalid URL or failed open
    emitter.instruction("ldp x29, x30, [sp, #80]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #96");                                     // release helper frame
    emitter.instruction("ret");                                                 // return failure
}

/// Emits the Linux x86_64 form of `__rt_http_open_url`.
fn emit_http_open_url_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: http_open_url ---");
    emitter.label_global("__rt_http_open_url");
    // Frame: [rbp-8]=url ptr [rbp-16]=url len [rbp-24]=host ptr
    //        [rbp-32]=host len [rbp-40]=path ptr [rbp-48]=path len
    //        [rbp-56]=addr len [rbp-88]=authority end [rbp-96]=has port.
    emitter.instruction("push rbp");                                            // preserve caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish helper frame pointer
    emitter.instruction("sub rsp, 112");                                        // reserve aligned locals
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save URL pointer
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save URL length

    emitter.instruction("mov r8, 7");                                           // scan index starts after "http://"
    emitter.label("__rt_fgc_url_http_slash_scan_x86");
    emitter.instruction("cmp r8, rdx");                                         // reached URL end while scanning for path?
    emitter.instruction("jge __rt_fgc_url_http_no_path_x86");                   // no slash: synthesize "/"
    emitter.instruction("cmp BYTE PTR [rax + r8], 0x2f");                       // slash starts the path?
    emitter.instruction("je __rt_fgc_url_http_have_path_x86");                  // path starts at this slash
    emitter.instruction("inc r8");                                              // advance scan index
    emitter.instruction("jmp __rt_fgc_url_http_slash_scan_x86");                // keep scanning for path
    emitter.label("__rt_fgc_url_http_no_path_x86");
    abi::emit_symbol_address(emitter, "r10", "_fgc_url_slash");                 // synthesized "/" path pointer
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save path pointer
    emitter.instruction("mov QWORD PTR [rbp - 48], 1");                         // save path length
    emitter.instruction("mov r8, rdx");                                         // authority end = URL length
    emitter.instruction("jmp __rt_fgc_url_http_after_path_x86");                // continue with authority parsing
    emitter.label("__rt_fgc_url_http_have_path_x86");
    emitter.instruction("lea r10, [rax + r8]");                                 // path pointer = URL + slash index
    emitter.instruction("mov QWORD PTR [rbp - 40], r10");                       // save path pointer
    emitter.instruction("mov r10, rdx");                                        // URL length
    emitter.instruction("sub r10, r8");                                         // path length = URL length - slash index
    emitter.instruction("mov QWORD PTR [rbp - 48], r10");                       // save path length
    emitter.label("__rt_fgc_url_http_after_path_x86");
    emitter.instruction("mov QWORD PTR [rbp - 88], r8");                        // save authority end

    emitter.instruction("mov r9, 7");                                           // host start index
    emitter.instruction("mov rcx, 7");                                          // userinfo scan index
    emitter.label("__rt_fgc_url_http_userinfo_scan_x86");
    emitter.instruction("cmp rcx, QWORD PTR [rbp - 88]");                       // reached authority end?
    emitter.instruction("jge __rt_fgc_url_http_userinfo_done_x86");             // host start is final
    emitter.instruction("cmp BYTE PTR [rax + rcx], 0x40");                      // '@' userinfo separator?
    emitter.instruction("jne __rt_fgc_url_http_userinfo_next_x86");             // not userinfo separator
    emitter.instruction("lea r9, [rcx + 1]");                                   // host starts after the separator
    emitter.label("__rt_fgc_url_http_userinfo_next_x86");
    emitter.instruction("inc rcx");                                             // advance authority scan
    emitter.instruction("jmp __rt_fgc_url_http_userinfo_scan_x86");             // keep scanning authority
    emitter.label("__rt_fgc_url_http_userinfo_done_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 88]");                       // authority end
    emitter.instruction("sub r10, r9");                                         // host/header length
    emitter.instruction("cmp r10, 0");                                          // empty authority after userinfo?
    emitter.instruction("jle __rt_http_open_url_fail_x86");                      // empty host is an invalid URL
    emitter.instruction("lea r11, [rax + r9]");                                 // host pointer inside original URL
    emitter.instruction("mov QWORD PTR [rbp - 24], r11");                       // save host/header pointer
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // save host/header length

    abi::emit_symbol_address(emitter, "r10", "_fgc_url_addr");                  // TCP address scratch buffer
    abi::emit_symbol_address(emitter, "r11", "_ftp_tcp_prefix");                // "tcp://" prefix source
    emitter.instruction("xor rcx, rcx");                                        // address write index
    emitter.label("__rt_fgc_url_http_tcp_prefix_x86");
    emitter.instruction("cmp rcx, 6");                                          // copied "tcp://" yet?
    emitter.instruction("jge __rt_fgc_url_http_tcp_prefix_done_x86");           // prefix copied
    emitter.instruction("mov r8b, BYTE PTR [r11 + rcx]");                       // prefix byte
    emitter.instruction("mov BYTE PTR [r10 + rcx], r8b");                       // store prefix byte
    emitter.instruction("inc rcx");                                             // advance address write index
    emitter.instruction("jmp __rt_fgc_url_http_tcp_prefix_x86");                // copy the next prefix byte
    emitter.label("__rt_fgc_url_http_tcp_prefix_done_x86");
    emitter.instruction("mov QWORD PTR [rbp - 96], 0");                         // has explicit port? 0/1
    emitter.instruction("xor r8, r8");                                          // host copy index
    emitter.label("__rt_fgc_url_http_host_copy_x86");
    emitter.instruction("cmp r8, QWORD PTR [rbp - 32]");                        // copied all host/header bytes?
    emitter.instruction("jge __rt_fgc_url_http_host_done_x86");                 // host copy complete
    emitter.instruction("mov r11, QWORD PTR [rbp - 24]");                       // host/header pointer
    emitter.instruction("mov r9b, BYTE PTR [r11 + r8]");                        // next host byte
    emitter.instruction("cmp r9b, 0x3a");                                       // ':' means an explicit port is present
    emitter.instruction("jne __rt_fgc_url_http_not_port_x86");                  // not a port separator
    emitter.instruction("mov QWORD PTR [rbp - 96], 1");                         // remember explicit port
    emitter.label("__rt_fgc_url_http_not_port_x86");
    emitter.instruction("mov BYTE PTR [r10 + rcx], r9b");                       // append host byte to TCP address
    emitter.instruction("inc r8");                                              // advance host copy index
    emitter.instruction("inc rcx");                                             // advance address write index
    emitter.instruction("jmp __rt_fgc_url_http_host_copy_x86");                 // copy the next host byte
    emitter.label("__rt_fgc_url_http_host_done_x86");
    emitter.instruction("cmp QWORD PTR [rbp - 96], 0");                         // was a port present?
    emitter.instruction("jne __rt_fgc_url_http_addr_done_x86");                 // explicit port: do not append default :80
    emitter.instruction("mov BYTE PTR [r10 + rcx], 0x3a");                      // append ':'
    emitter.instruction("inc rcx");                                             // advance address write index
    emitter.instruction("mov BYTE PTR [r10 + rcx], 0x38");                      // append '8'
    emitter.instruction("inc rcx");                                             // advance address write index
    emitter.instruction("mov BYTE PTR [r10 + rcx], 0x30");                      // append '0'
    emitter.instruction("inc rcx");                                             // advance address write index
    emitter.label("__rt_fgc_url_http_addr_done_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], rcx");                       // save TCP address length

    emitter.instruction("mov rdi, QWORD PTR [rbp - 24]");                       // host/header pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 32]");                       // host/header length
    emitter.instruction("mov rdx, QWORD PTR [rbp - 40]");                       // path pointer
    emitter.instruction("mov rcx, QWORD PTR [rbp - 48]");                       // path length
    emitter.instruction("call __rt_http_build_request");                        // build request into _http_req_scratch, returning length
    abi::emit_symbol_address(emitter, "rdi", "_fgc_url_addr");                  // TCP address pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 56]");                       // TCP address length
    abi::emit_symbol_address(emitter, "rdx", "_http_req_scratch");              // HTTP request pointer
    emitter.instruction("mov rcx, rax");                                        // HTTP request length
    emitter.instruction("call __rt_http_open");                                 // open HTTP response-body fd
    emitter.instruction("cmp rax, 0");                                          // did the URL open fail?
    emitter.instruction("jl __rt_http_open_url_fail_x86");                       // failed open returns PHP false
    emitter.instruction("add rsp, 112");                                        // release helper locals
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // rax = response-body fd

    emitter.label("__rt_http_open_url_fail_x86");
    emitter.instruction("mov rax, -1");                                         // invalid URL or failed open
    emitter.instruction("add rsp, 112");                                        // release helper locals
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return failure
}
