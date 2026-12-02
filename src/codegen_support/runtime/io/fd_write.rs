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
//!   reused unchanged); a normal fd issues the platform `write` syscall. A failed
//!   raw write returns `-errno` on every target (macOS carry-flag errors are negated).
//! - The raw path adds each requested length to `_rt_fd_write_len` and records the
//!   errno of a real failure (not `EAGAIN`/`EINTR`) in `_rt_fd_write_errno`;
//!   `__rt_fputcsv` clears both, then turns a recorded failure into PHP's notice
//!   and `false`. These are separate from `__rt_fwrite`'s record so a nested
//!   wrapper `fwrite()` cannot disturb a multi-segment CSV record.
//! - Leaf helper (no frame): the raw path syscalls then `ret`; the wrapper path
//!   tail-branches, preserving the caller's return address.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

use super::fwrite::EINTR;

/// Runtime word holding the errno of the first real `__rt_fd_write` failure (0 = none).
pub(crate) const FD_WRITE_ERRNO_SYMBOL: &str = "_rt_fd_write_errno";

/// Runtime word accumulating the bytes every raw `__rt_fd_write` call was asked to write.
pub(crate) const FD_WRITE_LEN_SYMBOL: &str = "_rt_fd_write_len";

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
    // -- count every requested byte so fputcsv() can report its whole record --
    abi::emit_load_symbol_to_reg(emitter, "x10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.instruction("add x10, x10, x2");                                    // add this segment's requested length
    abi::emit_store_reg_to_symbol(emitter, "x10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.syscall(4);                                                         // normal fd: write(fd, buf, len) → x0 = bytes written
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative result is -errno
        emitter.instruction("b.ge __rt_fd_write_done");                         // success: x0 is the byte count
        emitter.instruction("neg x0, x0");                                      // turn -errno into errno for the failure record
    } else {
        emitter.instruction("b.cc __rt_fd_write_done");                         // macOS: carry clear means x0 is the byte count
    }
    // -- failed write: x0 = errno; record real failures (not EAGAIN/EINTR), return -errno --
    emitter.instruction(&format!("cmp x0, #{}", emitter.platform.would_block_errno())); // transient would-block?
    emitter.instruction("b.eq __rt_fd_write_failed");                           // PHP reports no notice for EAGAIN
    emitter.instruction(&format!("cmp x0, #{}", EINTR));                        // interrupted before writing?
    emitter.instruction("b.eq __rt_fd_write_failed");                           // PHP reports no notice for EINTR
    abi::emit_store_reg_to_symbol(emitter, "x0", FD_WRITE_ERRNO_SYMBOL, 0);
    emitter.label("__rt_fd_write_failed");
    emitter.instruction("neg x0, x0");                                          // return -errno like the Linux kernel ABI
    emitter.label("__rt_fd_write_done");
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
    // -- count every requested byte so fputcsv() can report its whole record --
    abi::emit_load_symbol_to_reg(emitter, "r10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.instruction("add r10, rdx");                                        // add this segment's requested length
    abi::emit_store_reg_to_symbol(emitter, "r10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.instruction("mov eax, 1");                                          // syscall 1 = write on Linux x86_64
    emitter.instruction("syscall");                                             // normal fd: write(fd, buf, len) → rax = bytes written
    emitter.instruction("test rax, rax");                                       // negative = -errno
    emitter.instruction("jns __rt_fd_write_done_x86");                          // success: rax is the byte count
    // -- failed write: record real failures (not EAGAIN/EINTR), keep returning -errno --
    emitter.instruction(&format!("cmp rax, -{}", emitter.platform.would_block_errno())); // transient would-block?
    emitter.instruction("je __rt_fd_write_done_x86");                           // PHP reports no notice for EAGAIN
    emitter.instruction(&format!("cmp rax, -{}", EINTR));                       // interrupted before writing?
    emitter.instruction("je __rt_fd_write_done_x86");                           // PHP reports no notice for EINTR
    emitter.instruction("mov r10, rax");                                        // copy the negative result before forming errno
    emitter.instruction("neg r10");                                             // r10 = errno
    abi::emit_store_reg_to_symbol(emitter, "r10", FD_WRITE_ERRNO_SYMBOL, 0);
    emitter.label("__rt_fd_write_done_x86");
    emitter.instruction("ret");                                                 // return the byte count
}
