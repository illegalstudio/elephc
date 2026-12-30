//! Purpose:
//! Emits `__rt_stash_connect_host`, which records the transport host string of a
//! freshly connected `stream_socket_client` socket into the per-fd
//! `_stream_connect_host` table so `stream_socket_enable_crypto` can default the
//! TLS SNI / peer-name to it when no `ssl.peer_name` context option is set.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - The `stream_socket_client` builtin emitter, after a successful connect.
//!
//! Key details:
//! - The address is `[scheme://]host:port` (PHP's `tcp://example.com:443`); this
//!   strips a leading `scheme://`, then takes the host up to the LAST `:` (the
//!   port separator). A `[…]` IPv6 literal keeps its bracket bytes verbatim — the
//!   bracket payload is what `__rt_inet_addr_parse` resolved, and rustls accepts
//!   a bracketless form via the peer-name path; an IP SNI is simply ignored by a
//!   server, which is the safe PHP-compatible outcome.
//! - Memoir persists the host bytes and retires them when the descriptor closes; the
//!   destination table slot is reserved before persistence can allocate. They are
//!   stored as the `(ptr, len)` entry of `_stream_connect_host[fd]`, a growable
//!   per-fd table (`crate::codegen_support::fd_tables`), so any descriptor number works.
//! - The fd passes through unchanged (in on arg0, out in the result register) so
//!   the builtin can wrap the call transparently.

use crate::codegen_support::{emit::Emitter, platform::Arch};
use crate::codegen_support::fd_tables;
use elephc_memoir::{buffers::native_fd_owner::NativeFdOwner, strings::str_persist};

/// Emits `__rt_stash_connect_host(fd, addr_ptr, addr_len) -> fd`.
///
/// Inputs (AArch64): x0 = fd, x1 = address pointer, x2 = address length.
/// (x86_64): rdi = fd, rsi = address pointer, rdx = address length. Output:
/// x0 / rax = fd (unchanged). When `fd < 0` the helper is a no-op passthrough so
/// failed connects never touch the table.
pub fn emit_stash_connect_host(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_stash_connect_host_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: stash_connect_host ---");
    emitter.label_global("__rt_stash_connect_host");

    // Frame: 112 bytes. [sp,#0] fd, [sp,#8] host ptr, [sp,#16] host len,
    //   [sp,#32..48] saved x29/x30, [sp,#48..112] descriptor owner.
    emitter.instruction("sub sp, sp, #112");                                    // helper frame and native descriptor owner
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the fd for the table index and return value
    emitter.instruction("stp x1, x2, [sp, #8]");                                // preserve the address across owner activation

    // -- a failed connect (negative fd) records nothing --
    emitter.instruction("cmp x0, #0");                                          // is the fd negative (failed connect)?
    emitter.instruction("b.lt __rt_sch_done");                                  // negative fd → passthrough, no stash
    NativeFdOwner::emit_adopt_at(emitter, 48);
    emitter.instruction("ldp x1, x2, [sp, #8]");                                // restore the address after owner activation

    // -- strip a leading "scheme://" by scanning for "://" --
    emitter.instruction("mov x9, #0");                                          // host start offset within the address
    emitter.instruction("mov x10, #0");                                         // scheme scan index
    emitter.label("__rt_sch_scheme");
    emitter.instruction("add x11, x10, #3");                                    // need three bytes for "://"
    emitter.instruction("cmp x11, x2");                                         // do enough bytes remain?
    emitter.instruction("b.gt __rt_sch_have_start");                            // no "://" found → host starts at offset 0
    emitter.instruction("ldrb w12, [x1, x10]");                                 // load candidate ':' byte
    emitter.instruction("cmp w12, #58");                                        // is it ':'?
    emitter.instruction("b.ne __rt_sch_scheme_next");                           // not the scheme marker
    emitter.instruction("add x13, x10, #1");                                    // index of the first '/'
    emitter.instruction("ldrb w12, [x1, x13]");                                 // load candidate first '/'
    emitter.instruction("cmp w12, #47");                                        // is it '/'?
    emitter.instruction("b.ne __rt_sch_scheme_next");                           // not the scheme marker
    emitter.instruction("add x13, x10, #2");                                    // index of the second '/'
    emitter.instruction("ldrb w12, [x1, x13]");                                 // load candidate second '/'
    emitter.instruction("cmp w12, #47");                                        // is it '/'?
    emitter.instruction("b.ne __rt_sch_scheme_next");                           // not the scheme marker
    emitter.instruction("add x9, x10, #3");                                     // host begins just past "://"
    emitter.instruction("b __rt_sch_have_start");                               // scheme stripped — find the port separator
    emitter.label("__rt_sch_scheme_next");
    emitter.instruction("add x10, x10, #1");                                    // advance the scheme scan index
    emitter.instruction("b __rt_sch_scheme");                                   // keep scanning for "://"
    emitter.label("__rt_sch_have_start");

    // -- host pointer = addr + start; remaining length = addr_len - start --
    emitter.instruction("add x1, x1, x9");                                      // x1 = host pointer (past any scheme)
    emitter.instruction("sub x2, x2, x9");                                      // x2 = bytes from host start to end of address

    // -- find the LAST ':' in the remaining bytes — the port separator. A '['
    //    IPv6 literal has no bare ':' after its ']' unless a port follows, so a
    //    last-colon scan correctly trims an optional :port and keeps the
    //    bracketed body. --
    emitter.instruction("mov x10, #0");                                         // scan index
    emitter.instruction("mov x11, x2");                                         // host length defaults to the whole remainder
    emitter.label("__rt_sch_port");
    emitter.instruction("cmp x10, x2");                                         // scanned every byte?
    emitter.instruction("b.ge __rt_sch_persist");                               // no ':' → host length stays the full remainder
    emitter.instruction("ldrb w12, [x1, x10]");                                 // load the candidate byte
    emitter.instruction("cmp w12, #58");                                        // is it ':'?
    emitter.instruction("b.ne __rt_sch_port_next");                             // not a colon — keep scanning
    emitter.instruction("mov x11, x10");                                        // remember the colon offset as the host length
    emitter.label("__rt_sch_port_next");
    emitter.instruction("add x10, x10, #1");                                    // advance the colon scan index
    emitter.instruction("b __rt_sch_port");                                     // keep scanning for the last ':'
    emitter.label("__rt_sch_persist");
    emitter.instruction("str x1, [sp, #8]");                                    // save the host slice pointer for Memoir
    emitter.instruction("str x11, [sp, #16]");                                  // save the host length without its port

    // -- persist the host bytes (heap-owned) and store (ptr, len) in the table --
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the fd for the table index
    fd_tables::emit_reserve_connect_host(emitter, "x9", "x10");
    str_persist::emit_persist_from_frame(emitter, 8);
    emitter.instruction("ldr x9, [sp, #0]");                                    // reload the fd after persistence
    fd_tables::emit_publish_connect_host(emitter, "x9", "x1", "x2", "x10");
    NativeFdOwner::emit_transfer_at(emitter, 48);

    emitter.label("__rt_sch_done");
    emitter.instruction("ldr x0, [sp, #0]");                                    // return the fd unchanged
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #112");                                    // release the helper frame
    emitter.instruction("ret");                                                 // return to the stream_socket_client emitter
}

/// x86_64 implementation of `__rt_stash_connect_host`.
fn emit_stash_connect_host_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: stash_connect_host ---");
    emitter.label_global("__rt_stash_connect_host");

    // Frame: [rbp-8] fd, [rbp-16] host ptr, [rbp-24] host len,
    //   [rsp..rsp+64) descriptor owner. push rbp + sub 96 stays 16-aligned.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 96");                                         // spill slots and native descriptor owner
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the fd for the table index and return value
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // preserve the address across owner activation
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // preserve the address length across activation

    // -- a failed connect (negative fd) records nothing --
    emitter.instruction("cmp rdi, 0");                                          // is the fd negative (failed connect)?
    emitter.instruction("jl __rt_sch_done_x86");                                // negative fd → passthrough, no stash
    emitter.instruction("mov rax, rdi");                                        // owner activation takes the descriptor as its result
    NativeFdOwner::emit_adopt_at(emitter, 0);
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // restore the address after owner activation
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // restore the address length

    // -- strip a leading "scheme://" by scanning for "://" (rsi=ptr, rdx=len) --
    emitter.instruction("xor r9, r9");                                          // host start offset within the address
    emitter.instruction("xor r10, r10");                                        // scheme scan index
    emitter.label("__rt_sch_scheme_x86");
    emitter.instruction("lea r11, [r10 + 3]");                                  // need three bytes for "://"
    emitter.instruction("cmp r11, rdx");                                        // do enough bytes remain?
    emitter.instruction("jg __rt_sch_have_start_x86");                          // no "://" found → host starts at offset 0
    emitter.instruction("movzx ecx, BYTE PTR [rsi + r10]");                     // load candidate ':' byte
    emitter.instruction("cmp ecx, 58");                                         // is it ':'?
    emitter.instruction("jne __rt_sch_scheme_next_x86");                        // not the scheme marker
    emitter.instruction("movzx ecx, BYTE PTR [rsi + r10 + 1]");                 // load candidate first '/'
    emitter.instruction("cmp ecx, 47");                                         // is it '/'?
    emitter.instruction("jne __rt_sch_scheme_next_x86");                        // not the scheme marker
    emitter.instruction("movzx ecx, BYTE PTR [rsi + r10 + 2]");                 // load candidate second '/'
    emitter.instruction("cmp ecx, 47");                                         // is it '/'?
    emitter.instruction("jne __rt_sch_scheme_next_x86");                        // not the scheme marker
    emitter.instruction("lea r9, [r10 + 3]");                                   // host begins just past "://"
    emitter.instruction("jmp __rt_sch_have_start_x86");                         // scheme stripped — find the port separator
    emitter.label("__rt_sch_scheme_next_x86");
    emitter.instruction("inc r10");                                             // advance the scheme scan index
    emitter.instruction("jmp __rt_sch_scheme_x86");                             // keep scanning for "://"
    emitter.label("__rt_sch_have_start_x86");

    // -- host pointer = addr + start; remaining length = addr_len - start --
    emitter.instruction("add rsi, r9");                                         // rsi = host pointer (past any scheme)
    emitter.instruction("sub rdx, r9");                                         // rdx = bytes from host start to end of address

    // -- find the LAST ':' in the remaining bytes — the port separator --
    emitter.instruction("xor r10, r10");                                        // scan index
    emitter.instruction("mov r11, rdx");                                        // host length defaults to the whole remainder
    emitter.label("__rt_sch_port_x86");
    emitter.instruction("cmp r10, rdx");                                        // scanned every byte?
    emitter.instruction("jge __rt_sch_persist_x86");                            // no ':' → host length stays the full remainder
    emitter.instruction("movzx ecx, BYTE PTR [rsi + r10]");                     // load the candidate byte
    emitter.instruction("cmp ecx, 58");                                         // is it ':'?
    emitter.instruction("jne __rt_sch_port_next_x86");                          // not a colon — keep scanning
    emitter.instruction("mov r11, r10");                                        // remember the colon offset as the host length
    emitter.label("__rt_sch_port_next_x86");
    emitter.instruction("inc r10");                                             // advance the colon scan index
    emitter.instruction("jmp __rt_sch_port_x86");                               // keep scanning for the last ':'
    emitter.label("__rt_sch_persist_x86");

    // -- reserve the pair, then persist its bytes while the socket remains guarded --
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the host slice pointer for Memoir
    emitter.instruction("mov QWORD PTR [rbp - 24], r11");                       // save the host length without its port
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the fd for the table index
    fd_tables::emit_reserve_connect_host(emitter, "r9", "r10");
    str_persist::emit_persist_from_frame(emitter, 16);
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the fd after persistence
    fd_tables::emit_publish_connect_host(emitter, "r9", "rax", "rdx", "r10");
    NativeFdOwner::emit_transfer_at(emitter, 0);

    emitter.label("__rt_sch_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // return the fd unchanged
    emitter.instruction("add rsp, 96");                                         // release the helper frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the stream_socket_client emitter
}
