//! Purpose:
//! Emits `__rt_fd_write`, a thin "write these bytes to a descriptor" dispatcher
//! that routes a synthetic userspace-wrapper fd (`>= 0x40000000`) into the
//! wrapper's `stream_write` and a normal fd straight to the `write` syscall.
//! Lets descriptor-writing builtins that emit raw `write` syscalls (e.g.
//! `fputcsv`) transparently support userspace wrappers.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via
//!   `crate::codegen_support::runtime::io`.
//! - `__rt_fputcsv`'s field/separator/quote/newline write sites.
//!
//! Key details:
//! - Same ABI as a bare `write(fd, buf, len)`: fd/buf/len in x0/x1/x2 (AArch64)
//!   or rdi/rsi/rdx (x86_64); returns the byte count in x0/rax. A wrapper fd
//!   tail-calls `__rt_user_wrapper_fwrite` (so its return / register contract is
//!   reused unchanged); a normal fd issues the platform `write` syscall.
//! - The wrapper path tail-branches, preserving the caller's return address. The raw path
//!   first lets `__rt_ra_before_write` move the offset back to the logical position of a
//!   filtered read-ahead buffer (as `fwrite` does), then issues the syscall.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits `__rt_fd_write(fd, buf, len) -> bytes_written`, dispatching synthetic
/// wrapper descriptors to `__rt_user_wrapper_fwrite` and normal descriptors to
/// the `write` syscall.
pub fn emit_fd_write(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_fd_write_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: fd_write ---");
    emitter.label_global("__rt_fd_write");
    emitter.instruction("mov w9, #0x4000");                                     // load the high half of USER_WRAPPER_FD_BASE = 0x40000000
    emitter.instruction("lsl w9, w9, #16");                                     // shift into bits 30..16 to form 0x40000000
    emitter.instruction("cmp x0, x9");                                          // is this a synthetic user-wrapper fd?
    emitter.instruction("b.lt __rt_fd_write_real_fd");                          // not a wrapper fd → issue the real write syscall
    emitter.instruction("b __rt_user_wrapper_fwrite");                          // wrapper fd: tail-call stream_write (uncond → cross-atom safe)
    emitter.label("__rt_fd_write_real_fd");
    emitter.instruction("sub sp, sp, #48");                                     // frame for the write arguments
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("stp x0, x1, [sp, #0]");                                // save the fd and buffer pointer
    emitter.instruction("str x2, [sp, #16]");                                   // save the byte count
    emitter.instruction("bl __rt_ra_before_write");                             // write at the logical position of filtered reads
    emitter.instruction("ldp x0, x1, [sp, #0]");                                // restore the fd and buffer pointer
    emitter.instruction("ldr x2, [sp, #16]");                                   // restore the byte count
    emitter.syscall(4);                                                         // normal fd: write(fd, buf, len) → x0 = bytes written
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return the byte count
}

/// Emits the Linux x86_64 stream runtime helper for fd write.
fn emit_fd_write_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fd_write ---");
    emitter.label_global("__rt_fd_write");
    emitter.instruction("mov r9d, 0x40000000");                                 // USER_WRAPPER_FD_BASE
    emitter.instruction("cmp rdi, r9");                                         // is this a synthetic user-wrapper fd?
    emitter.instruction("jge __rt_user_wrapper_fwrite");                        // wrapper: tail-call stream_write (rdi=fd, rsi=ptr, rdx=len)
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("push rdi");                                            // save the fd
    emitter.instruction("push rsi");                                            // save the buffer pointer
    emitter.instruction("push rdx");                                            // save the byte count
    emitter.instruction("sub rsp, 8");                                          // keep the stack 16-byte aligned for the call
    emitter.instruction("call __rt_ra_before_write");                           // write at the logical position of filtered reads
    emitter.instruction("add rsp, 8");                                          // drop the alignment pad
    emitter.instruction("pop rdx");                                             // restore the byte count
    emitter.instruction("pop rsi");                                             // restore the buffer pointer
    emitter.instruction("pop rdi");                                             // restore the fd
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("mov eax, 1");                                          // syscall 1 = write on Linux x86_64
    emitter.instruction("syscall");                                             // normal fd: write(fd, buf, len) → rax = bytes written
    emitter.instruction("ret");                                                 // return the byte count
}
