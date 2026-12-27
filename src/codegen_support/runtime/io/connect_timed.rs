//! Purpose:
//! Emits `__rt_connect_timed`, the `connect()` step shared by the IPv4 and IPv6
//! `stream_socket_client()` helpers: it honors php's `$timeout` and
//! `STREAM_CLIENT_ASYNC_CONNECT` arguments.
//!
//! Called from:
//! - `__rt_stream_socket_client` and `__rt_stream_socket_client_v6` in place of a bare `connect`.
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - The lowering of `stream_socket_client()` publishes `$timeout` (microseconds + 1, so the
//!   zero-initialized slot means "not given") and `$flags` into `_stream_connect_timeout_us` and
//!   `_stream_connect_flags`; this helper consumes and clears both, so every other caller of the
//!   client runtime (`fsockopen()`) keeps php's `default_socket_timeout` of 60 seconds.
//! - A timed connect flips the socket to non-blocking, starts `connect()`, waits for writability
//!   with `select()` for at most the timeout, reads `SO_ERROR`, and restores the original
//!   blocking mode. A timeout reports `ETIMEDOUT` (60 on macOS, 110 on Linux), the code php
//!   reports for `connect timed out` on each platform.
//! - `STREAM_CLIENT_ASYNC_CONNECT` returns as soon as the connect is in progress (`EINPROGRESS`),
//!   with the descriptor back in blocking mode: php flags such a stream `blocked`, and a later
//!   write waits for the connection exactly like php's poll-then-send does.
//! - Failure stores the positive errno in `_stream_error_code` and returns -1; success returns 0.
//! - A negative timeout (infinite) without the async flag, or a descriptor beyond the two-word
//!   `fd_set` the runtime uses everywhere, takes the plain blocking `connect()`.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, platform::Platform};

/// Default connect timeout, php's `default_socket_timeout`, in microseconds.
const DEFAULT_TIMEOUT_US: u64 = 60_000_000;
/// `STREAM_CLIENT_ASYNC_CONNECT` bit of the `$flags` argument.
pub(crate) const STREAM_CLIENT_ASYNC_CONNECT: u64 = 2;

/// Per-platform socket constants: (O_NONBLOCK, EINPROGRESS, SOL_SOCKET, SO_ERROR, ETIMEDOUT).
fn constants(platform: Platform) -> (u64, u64, u64, u64, u64) {
    match platform {
        Platform::MacOS => (0x4, 36, 0xffff, 0x1007, 60),
        _ => (0x800, 115, 1, 4, 110),
    }
}

/// Emits `__rt_connect_timed(fd, sockaddr, sockaddr_len)`.
///
/// Inputs: x0/rdi = descriptor, x1/rsi = sockaddr pointer, x2/rdx = sockaddr length.
/// Output: x0/rax = 0 on success, -1 on failure with `_stream_error_code` set.
pub fn emit_connect_timed(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_connect_timed_linux_x86_64(emitter);
        return;
    }

    let plat = emitter.platform;
    let (nonblock, einprogress, sol_socket, so_error, etimedout) = constants(plat);
    // Linux syscalls return -errno, Darwin returns the positive errno with the carry flag set.
    let normalize_errno = if plat.needs_cmp_before_error_branch() {
        "neg x9, x0"
    } else {
        "mov x9, x0"
    };
    emitter.blank();
    emitter.comment("--- runtime: connect_timed ---");
    emitter.label_global("__rt_connect_timed");

    // Frame (128 bytes): [0..16) x29/x30, [16) fd, [24) sockaddr, [32) len, [40) timeout_us,
    //   [48) async flag, [56) original fcntl flags, [64) errno result, [72..88) write fd_set,
    //   [88) tv seconds, [96) tv micro/nanoseconds, [104) SO_ERROR value, [108) its length.
    emitter.instruction("sub sp, sp, #128");                                    // allocate the helper frame
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #16]");                                   // save the descriptor
    emitter.instruction("str x1, [sp, #24]");                                   // save the sockaddr pointer
    emitter.instruction("str x2, [sp, #32]");                                   // save the sockaddr length

    // -- consume the published timeout (0 = unset → php's 60 s default) and flags --
    abi::emit_symbol_address(emitter, "x9", "_stream_connect_timeout_us");
    emitter.instruction("ldr x10, [x9]");                                       // published timeout + 1, or 0 when unset
    emitter.instruction("str xzr, [x9]");                                       // consume the slot so other callers see the default
    emitter.instruction("cbnz x10, __rt_connect_timed_have_timeout");           // a timeout was published
    emitter.instruction(&format!("mov x10, #{}", DEFAULT_TIMEOUT_US & 0xffff)); // low half of the 60 s default in microseconds
    emitter.instruction(&format!("movk x10, #{}, lsl #16", DEFAULT_TIMEOUT_US >> 16)); // high half of the 60 s default
    emitter.instruction("add x10, x10, #1");                                    // re-bias so the common decrement below applies
    emitter.label("__rt_connect_timed_have_timeout");
    emitter.instruction("sub x10, x10, #1");                                    // undo the +1 bias
    emitter.instruction("str x10, [sp, #40]");                                  // save the timeout in microseconds (negative = infinite)
    abi::emit_symbol_address(emitter, "x9", "_stream_connect_flags");
    emitter.instruction("ldr x11, [x9]");                                       // published $flags
    emitter.instruction("str xzr, [x9]");                                       // consume the slot
    emitter.instruction(&format!("and x11, x11, #{}", STREAM_CLIENT_ASYNC_CONNECT)); // keep only STREAM_CLIENT_ASYNC_CONNECT
    emitter.instruction("str x11, [sp, #48]");                                  // save the async flag

    // -- choose between the plain blocking connect and the timed one --
    emitter.instruction("cmp x0, #128");                                        // descriptors beyond the fd_set bitmap cannot be waited on
    emitter.instruction("b.ge __rt_connect_timed_plain");                       // plain blocking connect
    emitter.instruction("cmp x10, #0");                                         // is the timeout infinite (negative)?
    emitter.instruction("b.ge __rt_connect_timed_timed");                       // finite timeout → timed connect
    emitter.instruction("cbnz x11, __rt_connect_timed_timed");                  // async connect never blocks, whatever the timeout
    emitter.label("__rt_connect_timed_plain");
    emitter.instruction("ldr x0, [sp, #16]");                                   // descriptor
    emitter.instruction("ldr x1, [sp, #24]");                                   // sockaddr pointer
    emitter.instruction("ldr x2, [sp, #32]");                                   // sockaddr length
    emitter.syscall(98);
    if plat.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative result means failure
    }
    emitter.instruction(&plat.branch_on_syscall_success("__rt_connect_timed_ok")); // plain connect succeeded
    emitter.instruction(normalize_errno);                                       // normalize the failure into a positive errno
    emitter.instruction("str x9, [sp, #64]");                                   // remember the failure errno
    emitter.instruction("b __rt_connect_timed_fail");                           // report the failure

    emitter.label("__rt_connect_timed_timed");
    // -- fcntl(fd, F_GETFL) then fcntl(fd, F_SETFL, flags | O_NONBLOCK) --
    emitter.instruction("ldr x0, [sp, #16]");                                   // descriptor
    emitter.instruction("mov x1, #3");                                          // F_GETFL
    emitter.instruction("mov x2, #0");                                          // unused argument
    emitter.syscall(92);
    emitter.instruction("str x0, [sp, #56]");                                   // remember the original flags
    emitter.instruction("mov x2, x0");                                          // original flags as the base for F_SETFL
    emitter.instruction(&format!("orr x2, x2, #{}", nonblock));                 // add O_NONBLOCK
    emitter.instruction("ldr x0, [sp, #16]");                                   // descriptor
    emitter.instruction("mov x1, #4");                                          // F_SETFL
    emitter.syscall(92);

    // -- connect(fd, sockaddr, len) on the non-blocking socket --
    emitter.instruction("ldr x0, [sp, #16]");                                   // descriptor
    emitter.instruction("ldr x1, [sp, #24]");                                   // sockaddr pointer
    emitter.instruction("ldr x2, [sp, #32]");                                   // sockaddr length
    emitter.syscall(98);
    if plat.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative result means failure
    }
    emitter.instruction(&plat.branch_on_syscall_success("__rt_connect_timed_connected")); // connected immediately (loopback)
    emitter.instruction(normalize_errno);                                       // normalize the failure into a positive errno
    emitter.instruction("str x9, [sp, #64]");                                   // remember the failure errno
    emitter.instruction(&format!("cmp x9, #{}", einprogress));                  // is the connection merely in progress?
    emitter.instruction("b.ne __rt_connect_timed_restore");                     // a real failure: restore the flags and report it
    emitter.instruction("ldr x9, [sp, #48]");                                   // async flag
    emitter.instruction("cbnz x9, __rt_connect_timed_connected");               // async connect: hand the in-progress socket back

    // -- wait for writability: select(128, NULL, &wfds, NULL, &timeout) --
    emitter.instruction("str xzr, [sp, #72]");                                  // clear fd_set word 0
    emitter.instruction("str xzr, [sp, #80]");                                  // clear fd_set word 1
    emitter.instruction("ldr x9, [sp, #16]");                                   // descriptor for the bit position
    emitter.instruction("mov x10, #1");                                         // bit seed
    emitter.instruction("cmp x9, #64");                                         // does the descriptor fall into word 0?
    emitter.instruction("b.lt __rt_connect_timed_word0");                       // fd < 64: word 0
    emitter.instruction("sub x9, x9, #64");                                     // index inside word 1
    emitter.instruction("lsl x10, x10, x9");                                    // shift the bit into place
    emitter.instruction("str x10, [sp, #80]");                                  // set the bit in word 1
    emitter.instruction("b __rt_connect_timed_fdset_done");                     // skip word-0 setup
    emitter.label("__rt_connect_timed_word0");
    emitter.instruction("lsl x10, x10, x9");                                    // shift the bit into place
    emitter.instruction("str x10, [sp, #72]");                                  // set the bit in word 0
    emitter.label("__rt_connect_timed_fdset_done");
    emitter.instruction("ldr x9, [sp, #40]");                                   // timeout in microseconds
    emitter.instruction("mov x10, #0x4240");                                    // low half of 1_000_000
    emitter.instruction("movk x10, #0xF, lsl #16");                             // x10 = 1_000_000
    emitter.instruction("udiv x11, x9, x10");                                   // whole seconds
    emitter.instruction("msub x12, x11, x10, x9");                              // remaining microseconds
    emitter.instruction("str x11, [sp, #88]");                                  // timeout seconds
    if plat == Platform::Linux {
        emitter.instruction("mov x10, #1000");                                  // nanoseconds per microsecond
        emitter.instruction("mul x12, x12, x10");                               // pselect6 takes a timespec
    }
    emitter.instruction("str x12, [sp, #96]");                                  // timeout fractional field
    emitter.instruction("mov x0, #128");                                        // examine descriptors 0..127
    emitter.instruction("mov x1, #0");                                          // no readfds
    emitter.instruction("add x2, sp, #72");                                     // writefds: connection completion
    emitter.instruction("mov x3, #0");                                          // no exceptfds
    emitter.instruction("add x4, sp, #88");                                     // timeout struct
    emitter.instruction("mov x5, #0");                                          // pselect6 signal mask (NULL); ignored by macOS select
    emitter.syscall(93);
    if plat.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative result means failure
    }
    emitter.instruction(&plat.branch_on_syscall_success("__rt_connect_timed_selected")); // select returned a count
    emitter.instruction(normalize_errno);                                       // normalize the failure into a positive errno
    emitter.instruction("str x9, [sp, #64]");                                   // remember the select failure
    emitter.instruction("b __rt_connect_timed_restore");                        // restore the flags and report it
    emitter.label("__rt_connect_timed_selected");
    emitter.instruction("cbnz x0, __rt_connect_timed_writable");                // the socket became writable
    emitter.instruction(&format!("mov x9, #{}", etimedout));                    // php reports ETIMEDOUT when the connect timed out
    emitter.instruction("str x9, [sp, #64]");                                   // remember the timeout
    emitter.instruction("b __rt_connect_timed_restore");                        // restore the flags and report it

    // -- getsockopt(fd, SOL_SOCKET, SO_ERROR, &err, &len) --
    emitter.label("__rt_connect_timed_writable");
    emitter.instruction("str wzr, [sp, #104]");                                 // clear the SO_ERROR slot
    emitter.instruction("mov w9, #4");                                          // sizeof(int)
    emitter.instruction("str w9, [sp, #108]");                                  // option length in/out
    emitter.instruction("ldr x0, [sp, #16]");                                   // descriptor
    emitter.instruction(&format!("mov x1, #{}", sol_socket));                   // SOL_SOCKET
    emitter.instruction(&format!("mov x2, #{}", so_error));                     // SO_ERROR
    emitter.instruction("add x3, sp, #104");                                    // option value
    emitter.instruction("add x4, sp, #108");                                    // option length
    emitter.syscall(118);
    emitter.instruction("ldr w9, [sp, #104]");                                  // pending socket error (0 = connected)
    emitter.instruction("str x9, [sp, #64]");                                   // errno result for the restore step
    emitter.instruction("b __rt_connect_timed_restore");                        // restore the flags and report

    emitter.label("__rt_connect_timed_connected");
    emitter.instruction("str xzr, [sp, #64]");                                  // no error

    // -- restore the original blocking mode, then report the stored errno --
    emitter.label("__rt_connect_timed_restore");
    emitter.instruction("ldr x0, [sp, #16]");                                   // descriptor
    emitter.instruction("mov x1, #4");                                          // F_SETFL
    emitter.instruction("ldr x2, [sp, #56]");                                   // original flags
    emitter.syscall(92);
    emitter.instruction("ldr x9, [sp, #64]");                                   // stored errno (0 = success)
    emitter.instruction("cbz x9, __rt_connect_timed_ok");                       // connected
    emitter.label("__rt_connect_timed_fail");
    emitter.instruction("ldr x9, [sp, #64]");                                   // failing errno
    abi::emit_store_reg_to_symbol(emitter, "x9", "_stream_error_code", 0);
    emitter.instruction("mov x0, #-1");                                         // -1 reports the failure
    emitter.instruction("b __rt_connect_timed_ret");                            // return it
    emitter.label("__rt_connect_timed_ok");
    emitter.instruction("mov x0, #0");                                          // 0 reports success
    emitter.label("__rt_connect_timed_ret");
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #128");                                    // release the helper frame
    emitter.instruction("ret");                                                 // return to the client helper
}

/// Linux x86_64 flavor of `__rt_connect_timed`; same contract as the AArch64 helper.
fn emit_connect_timed_linux_x86_64(emitter: &mut Emitter) {
    let (nonblock, einprogress, sol_socket, so_error, etimedout) = constants(Platform::Linux);
    emitter.blank();
    emitter.comment("--- runtime: connect_timed ---");
    emitter.label_global("__rt_connect_timed");

    // Frame (rbp-relative): -8 fd, -16 sockaddr, -24 len, -32 timeout_us, -40 async flag,
    //   -48 original fcntl flags, -56 errno result, -72/-64 write fd_set words 0/1, -88 tv seconds,
    //   -80 tv nanoseconds, -96 SO_ERROR value (int), -92 its length (int).
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 96");                                         // allocate the helper locals
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the descriptor
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the sockaddr pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the sockaddr length

    // -- consume the published timeout (0 = unset → php's 60 s default) and flags --
    abi::emit_symbol_address(emitter, "r9", "_stream_connect_timeout_us");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // published timeout + 1, or 0 when unset
    emitter.instruction("mov QWORD PTR [r9], 0");                               // consume the slot so other callers see the default
    emitter.instruction("test r10, r10");                                       // was a timeout published?
    emitter.instruction("jnz __rt_connect_timed_have_timeout_x86");             // yes
    emitter.instruction(&format!("mov r10, {}", DEFAULT_TIMEOUT_US + 1));       // php's 60 s default, biased like a published value
    emitter.label("__rt_connect_timed_have_timeout_x86");
    emitter.instruction("sub r10, 1");                                          // undo the +1 bias
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // save the timeout in microseconds (negative = infinite)
    abi::emit_symbol_address(emitter, "r9", "_stream_connect_flags");
    emitter.instruction("mov r11, QWORD PTR [r9]");                             // published $flags
    emitter.instruction("mov QWORD PTR [r9], 0");                               // consume the slot
    emitter.instruction(&format!("and r11, {}", STREAM_CLIENT_ASYNC_CONNECT));  // keep only STREAM_CLIENT_ASYNC_CONNECT
    emitter.instruction("mov QWORD PTR [rbp - 40], r11");                       // save the async flag

    // -- choose between the plain blocking connect and the timed one --
    emitter.instruction("cmp rdi, 128");                                        // descriptors beyond the fd_set bitmap cannot be waited on
    emitter.instruction("jge __rt_connect_timed_plain_x86");                    // plain blocking connect
    emitter.instruction("test r10, r10");                                       // is the timeout infinite (negative)?
    emitter.instruction("jns __rt_connect_timed_timed_x86");                    // finite timeout → timed connect
    emitter.instruction("test r11, r11");                                       // async connect never blocks, whatever the timeout
    emitter.instruction("jnz __rt_connect_timed_timed_x86");                    // async → timed path
    emitter.label("__rt_connect_timed_plain_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // descriptor
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // sockaddr pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // sockaddr length
    emitter.instruction("mov eax, 42");                                         // Linux x86_64 syscall 42 = connect
    emitter.instruction("syscall");                                             // connect the socket
    emitter.instruction("test rax, rax");                                       // did connect() fail?
    emitter.instruction("jns __rt_connect_timed_ok_x86");                       // plain connect succeeded
    emitter.instruction("neg rax");                                             // normalize the negative errno
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // remember the failure errno
    emitter.instruction("jmp __rt_connect_timed_fail_x86");                     // report the failure

    emitter.label("__rt_connect_timed_timed_x86");
    // -- fcntl(fd, F_GETFL) then fcntl(fd, F_SETFL, flags | O_NONBLOCK) --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // descriptor
    emitter.instruction("mov esi, 3");                                          // F_GETFL
    emitter.instruction("xor edx, edx");                                        // unused argument
    emitter.instruction("mov eax, 72");                                         // Linux x86_64 syscall 72 = fcntl
    emitter.instruction("syscall");                                             // read the descriptor flags
    emitter.instruction("mov QWORD PTR [rbp - 48], rax");                       // remember the original flags
    emitter.instruction("mov rdx, rax");                                        // original flags as the base for F_SETFL
    emitter.instruction(&format!("or rdx, {}", nonblock));                      // add O_NONBLOCK
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // descriptor
    emitter.instruction("mov esi, 4");                                          // F_SETFL
    emitter.instruction("mov eax, 72");                                         // Linux x86_64 syscall 72 = fcntl
    emitter.instruction("syscall");                                             // make the socket non-blocking

    // -- connect(fd, sockaddr, len) on the non-blocking socket --
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // descriptor
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // sockaddr pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // sockaddr length
    emitter.instruction("mov eax, 42");                                         // Linux x86_64 syscall 42 = connect
    emitter.instruction("syscall");                                             // start the connection
    emitter.instruction("test rax, rax");                                       // did connect() fail?
    emitter.instruction("jns __rt_connect_timed_connected_x86");                // connected immediately
    emitter.instruction("neg rax");                                             // normalize the negative errno
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // remember the failure errno
    emitter.instruction(&format!("cmp rax, {}", einprogress));                  // is the connection merely in progress?
    emitter.instruction("jne __rt_connect_timed_restore_x86");                  // a real failure: restore the flags and report it
    emitter.instruction("cmp QWORD PTR [rbp - 40], 0");                         // async flag?
    emitter.instruction("jne __rt_connect_timed_connected_x86");                // async connect: hand the in-progress socket back

    // -- wait for writability: pselect6(128, NULL, &wfds, NULL, &timeout, NULL) --
    emitter.instruction("mov QWORD PTR [rbp - 72], 0");                         // clear fd_set word 0
    emitter.instruction("mov QWORD PTR [rbp - 64], 0");                         // clear fd_set word 1
    emitter.instruction("mov rcx, QWORD PTR [rbp - 8]");                        // descriptor for the bit position
    emitter.instruction("mov rax, 1");                                          // bit seed
    emitter.instruction("cmp rcx, 64");                                         // does the descriptor fall into word 0?
    emitter.instruction("jl __rt_connect_timed_word0_x86");                     // fd < 64: word 0
    emitter.instruction("sub rcx, 64");                                         // index inside word 1
    emitter.instruction("shl rax, cl");                                         // shift the bit into place
    emitter.instruction("mov QWORD PTR [rbp - 64], rax");                       // set the bit in word 1
    emitter.instruction("jmp __rt_connect_timed_fdset_done_x86");               // skip word-0 setup
    emitter.label("__rt_connect_timed_word0_x86");
    emitter.instruction("shl rax, cl");                                         // shift the bit into place
    emitter.instruction("mov QWORD PTR [rbp - 72], rax");                       // set the bit in word 0
    emitter.label("__rt_connect_timed_fdset_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // timeout in microseconds
    emitter.instruction("xor edx, edx");                                        // clear the high dividend word
    emitter.instruction("mov rcx, 1000000");                                    // microseconds per second
    emitter.instruction("div rcx");                                             // rax = seconds, rdx = remaining microseconds
    emitter.instruction("mov QWORD PTR [rbp - 88], rax");                       // timeout seconds
    emitter.instruction("imul rdx, rdx, 1000");                                 // pselect6 takes a timespec: nanoseconds
    emitter.instruction("mov QWORD PTR [rbp - 80], rdx");                       // timeout nanoseconds
    emitter.instruction("mov edi, 128");                                        // examine descriptors 0..127
    emitter.instruction("xor esi, esi");                                        // no readfds
    emitter.instruction("lea rdx, [rbp - 72]");                                 // writefds: connection completion
    emitter.instruction("xor r10d, r10d");                                      // no exceptfds
    emitter.instruction("lea r8, [rbp - 88]");                                  // timeout struct
    emitter.instruction("xor r9d, r9d");                                        // no signal mask
    emitter.instruction("mov eax, 270");                                        // Linux x86_64 syscall 270 = pselect6
    emitter.instruction("syscall");                                             // wait for the connection to complete
    emitter.instruction("test rax, rax");                                       // did select fail, time out or report readiness?
    emitter.instruction("jg __rt_connect_timed_writable_x86");                  // the socket became writable
    emitter.instruction("je __rt_connect_timed_timeout_x86");                   // the wait expired
    emitter.instruction("neg rax");                                             // normalize the negative errno
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // remember the select failure
    emitter.instruction("jmp __rt_connect_timed_restore_x86");                  // restore the flags and report it
    emitter.label("__rt_connect_timed_timeout_x86");
    emitter.instruction(&format!("mov QWORD PTR [rbp - 56], {}", etimedout));   // php reports ETIMEDOUT when the connect timed out
    emitter.instruction("jmp __rt_connect_timed_restore_x86");                  // restore the flags and report it

    // -- getsockopt(fd, SOL_SOCKET, SO_ERROR, &err, &len) --
    emitter.label("__rt_connect_timed_writable_x86");
    emitter.instruction("mov DWORD PTR [rbp - 96], 0");                         // clear the SO_ERROR slot
    emitter.instruction("mov DWORD PTR [rbp - 92], 4");                         // sizeof(int) as the in/out option length
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // descriptor
    emitter.instruction(&format!("mov esi, {}", sol_socket));                   // SOL_SOCKET
    emitter.instruction(&format!("mov edx, {}", so_error));                     // SO_ERROR
    emitter.instruction("lea r10, [rbp - 96]");                                 // option value
    emitter.instruction("lea r8, [rbp - 92]");                                  // option length
    emitter.instruction("mov eax, 55");                                         // Linux x86_64 syscall 55 = getsockopt
    emitter.instruction("syscall");                                             // read the pending socket error
    emitter.instruction("mov eax, DWORD PTR [rbp - 96]");                       // pending socket error (0 = connected)
    emitter.instruction("mov QWORD PTR [rbp - 56], rax");                       // errno result for the restore step
    emitter.instruction("jmp __rt_connect_timed_restore_x86");                  // restore the flags and report

    emitter.label("__rt_connect_timed_connected_x86");
    emitter.instruction("mov QWORD PTR [rbp - 56], 0");                         // no error

    // -- restore the original blocking mode, then report the stored errno --
    emitter.label("__rt_connect_timed_restore_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // descriptor
    emitter.instruction("mov esi, 4");                                          // F_SETFL
    emitter.instruction("mov rdx, QWORD PTR [rbp - 48]");                       // original flags
    emitter.instruction("mov eax, 72");                                         // Linux x86_64 syscall 72 = fcntl
    emitter.instruction("syscall");                                             // restore the blocking mode
    emitter.instruction("cmp QWORD PTR [rbp - 56], 0");                         // stored errno (0 = success)
    emitter.instruction("je __rt_connect_timed_ok_x86");                        // connected
    emitter.label("__rt_connect_timed_fail_x86");
    emitter.instruction("mov r9, QWORD PTR [rbp - 56]");                        // failing errno
    abi::emit_store_reg_to_symbol(emitter, "r9", "_stream_error_code", 0);
    emitter.instruction("mov rax, -1");                                         // -1 reports the failure
    emitter.instruction("jmp __rt_connect_timed_ret_x86");                      // return it
    emitter.label("__rt_connect_timed_ok_x86");
    emitter.instruction("xor eax, eax");                                        // 0 reports success
    emitter.label("__rt_connect_timed_ret_x86");
    emitter.instruction("add rsp, 96");                                         // release the helper locals
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the client helper
}
