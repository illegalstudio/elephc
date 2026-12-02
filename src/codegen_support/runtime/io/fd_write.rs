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
//!   calls `__rt_user_wrapper_fwrite` and returns its result unchanged; a normal fd issues the platform `write` syscall. A failed
//!   raw write returns `-errno` on every target (macOS carry-flag errors are negated).
//! - The raw path adds each requested length to `_rt_fd_write_len` and records the
//!   errno of a real failure in `_rt_fd_write_errno` (a later failure overwrites an
//!   earlier one). Like php's `php_stdiop_write`, `EAGAIN` returns 0 and `EINTR`
//!   returns `-errno` without a record. `__rt_fputcsv` clears both, then turns a
//!   recorded failure into PHP's notice and `false`. These are separate from
//!   `__rt_fwrite`'s record, and the wrapper path saves and restores them around
//!   `stream_write()`, so a nested `fwrite()`/`fputcsv()` cannot disturb a
//!   multi-segment CSV record.
//! - The raw path is a frameless leaf; the wrapper path calls through a small frame.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};

use super::fwrite::EINTR;

/// Runtime word holding the errno of the latest real `__rt_fd_write` failure (0 = none).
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
    // -- wrapper fd: stream_write() may run a nested fputcsv() that resets the record,
    //    so save the caller's record around the call and restore it afterwards --
    emitter.instruction("sub sp, sp, #32");                                     // frame: saved record words plus frame pointer/link
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address around the wrapper call
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame pointer
    abi::emit_load_symbol_to_reg(emitter, "x10", FD_WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("str x10, [sp, #0]");                                   // save the caller's recorded errno
    abi::emit_load_symbol_to_reg(emitter, "x10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.instruction("str x10, [sp, #8]");                                   // save the caller's requested-byte total
    emitter.instruction("bl __rt_user_wrapper_fwrite");                         // run the wrapper's stream_write; x0 = its result
    emitter.instruction("ldr x10, [sp, #0]");                                   // reload the caller's recorded errno
    abi::emit_store_reg_to_symbol(emitter, "x10", FD_WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("ldr x10, [sp, #8]");                                   // reload the caller's requested-byte total
    abi::emit_store_reg_to_symbol(emitter, "x10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the wrapper-call frame
    emitter.instruction("ret");                                                 // return the wrapper's write result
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
    // -- failed write: x0 = errno. EAGAIN writes zero bytes silently (php_stdiop_write);
    //    EINTR fails silently; any other errno is recorded (overwriting an earlier one) --
    emitter.instruction(&format!("cmp x0, #{}", emitter.platform.would_block_errno())); // transient would-block?
    emitter.instruction("b.ne __rt_fd_write_not_again");                        // no: inspect the failure further
    emitter.instruction("mov x0, #0");                                          // EAGAIN: report zero bytes written, like PHP
    emitter.instruction("ret");                                                 // return the zero byte count
    emitter.label("__rt_fd_write_not_again");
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
    emitter.instruction("jge __rt_fd_write_wrapper_x86");                       // wrapper: call stream_write around a saved failure record
    // -- count every requested byte so fputcsv() can report its whole record --
    abi::emit_load_symbol_to_reg(emitter, "r10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.instruction("add r10, rdx");                                        // add this segment's requested length
    abi::emit_store_reg_to_symbol(emitter, "r10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.instruction("mov eax, 1");                                          // syscall 1 = write on Linux x86_64
    emitter.instruction("syscall");                                             // normal fd: write(fd, buf, len) → rax = bytes written
    emitter.instruction("test rax, rax");                                       // negative = -errno
    emitter.instruction("jns __rt_fd_write_done_x86");                          // success: rax is the byte count
    // -- failed write: EAGAIN writes zero bytes silently (php_stdiop_write); EINTR fails
    //    silently; any other errno is recorded (overwriting an earlier one) --
    emitter.instruction(&format!("cmp rax, -{}", emitter.platform.would_block_errno())); // transient would-block?
    emitter.instruction("jne __rt_fd_write_not_again_x86");                     // no: inspect the failure further
    emitter.instruction("xor eax, eax");                                        // EAGAIN: report zero bytes written, like PHP
    emitter.instruction("ret");                                                 // return the zero byte count
    emitter.label("__rt_fd_write_not_again_x86");
    emitter.instruction(&format!("cmp rax, -{}", EINTR));                       // interrupted before writing?
    emitter.instruction("je __rt_fd_write_done_x86");                           // PHP reports no notice for EINTR
    emitter.instruction("mov r10, rax");                                        // copy the negative result before forming errno
    emitter.instruction("neg r10");                                             // r10 = errno
    abi::emit_store_reg_to_symbol(emitter, "r10", FD_WRITE_ERRNO_SYMBOL, 0);
    emitter.label("__rt_fd_write_done_x86");
    emitter.instruction("ret");                                                 // return the byte count

    // -- wrapper fd: stream_write() may run a nested fputcsv() that resets the record,
    //    so save the caller's record around the call and restore it afterwards --
    emitter.label("__rt_fd_write_wrapper_x86");
    emitter.instruction("push rbp");                                            // save the caller frame pointer and realign rsp
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 16");                                         // two saved record words, keeping rsp 16-byte aligned
    abi::emit_load_symbol_to_reg(emitter, "r10", FD_WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("mov QWORD PTR [rsp], r10");                            // save the caller's recorded errno
    abi::emit_load_symbol_to_reg(emitter, "r10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.instruction("mov QWORD PTR [rsp + 8], r10");                        // save the caller's requested-byte total
    emitter.instruction("call __rt_user_wrapper_fwrite");                       // run the wrapper's stream_write; rax = its result
    emitter.instruction("mov r10, QWORD PTR [rsp]");                            // reload the caller's recorded errno
    abi::emit_store_reg_to_symbol(emitter, "r10", FD_WRITE_ERRNO_SYMBOL, 0);
    emitter.instruction("mov r10, QWORD PTR [rsp + 8]");                        // reload the caller's requested-byte total
    abi::emit_store_reg_to_symbol(emitter, "r10", FD_WRITE_LEN_SYMBOL, 0);
    emitter.instruction("mov rsp, rbp");                                        // release the saved record words
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the wrapper's write result
}
