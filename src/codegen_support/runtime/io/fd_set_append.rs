//! Purpose:
//! Emits `__rt_fd_set_append`, which turns an already-open descriptor into an appending one.
//!
//! Called from:
//! - `crate::codegen::lower_inst::builtins::io::fopen_core`, for a `php://memory` or
//!   `php://temp` stream opened with an `a` mode.
//!
//! Key details:
//! - php's `a` modes send every write to the END of the stream, whatever `fseek()` did:
//!   `fopen("php://temp","a+")`, write `hello`, `fseek(0)`, write `world` answers `helloworld`,
//!   not `world`. A real file gets that from `O_APPEND` at `open()`; the in-memory backend is a
//!   `tmpfile()` descriptor created without any mode, so it silently OVERWROTE.
//! - Setting the flag on the descriptor rather than special-casing the write path means the
//!   append bookkeeping that already exists for files — `STREAM_APPEND_SKIP_OFFSET`, which is
//!   what keeps `ftell()` reporting php's logical cursor rather than the descriptor's — applies
//!   unchanged, instead of being reimplemented for a second backend.

use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Emits `__rt_fd_set_append_if_mode(fd, mode_ptr, mode_len) -> fd`.
///
/// The same job as [`emit_fd_set_append`], decided at RUN TIME: php looks for an `a` ANYWHERE in
/// the mode string, so `a`, `a+` and `ab+` all append. A mode that is a compile-time literal is
/// still folded by the caller and reaches `__rt_fd_set_append` directly — this one exists for
/// `fopen($path, $mode)`, where the flag was simply never set.
///
/// The descriptor arrives and leaves in the INT RESULT register (`x0` / `rax`), exactly as the
/// unconditional helper does, so the two are interchangeable in an open sequence. The mode
/// travels in `x1`/`x2` and `rsi`/`rdx`.
pub fn emit_fd_set_append_if_mode(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fd_set_append_if_mode ---");
    emitter.label_global("__rt_fd_set_append_if_mode");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("mov x9, #0");                                  // scan index
            emitter.label("__rt_fdsaim_scan");
            emitter.instruction("cmp x9, x2");                                  // every mode byte looked at?
            emitter.instruction("b.ge __rt_fdsaim_no");                         // no `a`: leave the descriptor alone
            emitter.instruction("ldrb w10, [x1, x9]");                          // load the field
            emitter.instruction("cmp w10, #97");                                // 'a'
            emitter.instruction("b.eq __rt_fdsaim_yes");                        // branch to __rt_fdsaim_yes
            emitter.instruction("add x9, x9, #1");                              // compute the address or sum
            emitter.instruction("b __rt_fdsaim_scan");                          // branch to __rt_fdsaim_scan
            emitter.label("__rt_fdsaim_yes");
            // CALLED, not branched to: macOS dead-strips at atom boundaries and a branch into
            // another symbol's atom dies with it.
            emitter.instruction("sub sp, sp, #16");                             // adjust the value
            emitter.instruction("str x30, [sp, #0]");                           // preserve the return address
            emitter.instruction("bl __rt_fd_set_append");                       // answers the same descriptor
            emitter.instruction("ldr x30, [sp, #0]");                           // load the field
            emitter.instruction("add sp, sp, #16");                             // compute the address or sum
            emitter.label("__rt_fdsaim_no");
            emitter.instruction("ret");                                         // the descriptor is already in x0
        }
        Arch::X86_64 => {
            emitter.instruction("xor r9, r9");                                  // scan index
            emitter.label("__rt_fdsaim_scan_x86");
            emitter.instruction("cmp r9, rdx");                                 // every mode byte looked at?
            emitter.instruction("jge __rt_fdsaim_no_x86");                      // no `a`: leave the descriptor alone
            emitter.instruction("movzx r10d, BYTE PTR [rsi + r9]");             // load the field
            emitter.instruction("cmp r10b, 97");                                // 'a'
            emitter.instruction("je __rt_fdsaim_yes_x86");                      // branch to __rt_fdsaim_yes_x86
            emitter.instruction("inc r9");                                      // apply the arithmetic operation
            emitter.instruction("jmp __rt_fdsaim_scan_x86");                    // branch to __rt_fdsaim_scan_x86
            emitter.label("__rt_fdsaim_yes_x86");
            // See the AArch64 arm: called, not jumped to. `sub rsp, 8` keeps the callee's own
            // `call` on the 16-byte boundary System V requires — see `runtime::sysv_call_alignment`.
            emitter.instruction("sub rsp, 8");                                  // adjust the value
            emitter.instruction("call __rt_fd_set_append");                     // answers the same descriptor
            emitter.instruction("add rsp, 8");                                  // compute the address or sum
            emitter.label("__rt_fdsaim_no_x86");
            emitter.instruction("ret");                                         // the descriptor is already in rax
        }
    }
}

/// Emits `__rt_fd_set_append(fd) -> fd`, adding `O_APPEND` to an open descriptor.
///
/// The descriptor arrives and leaves in the INT RESULT register — `x0` on AArch64, `rax` on
/// x86_64 — because the helper is spliced into an open sequence that carries the fd there and
/// hands it straight to `box_stream_fd_or_false_result`. A failed `fcntl` is ignored: the stream
/// is still usable, it just will not append.
pub fn emit_fd_set_append(emitter: &mut Emitter) {
    let plat = emitter.platform;
    let append = plat.o_append();
    emitter.blank();
    emitter.comment("--- runtime: fd_set_append ---");
    emitter.label_global("__rt_fd_set_append");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #16");                             // scratch for the descriptor
            emitter.instruction("str x0, [sp, #0]");                            // save it across both fcntl calls
            emitter.instruction("cmp x0, #0");                                  // a failed open answers a negative fd
            emitter.instruction("b.lt __rt_fdsa_done");                         // nothing to set on it
            emitter.instruction("mov x1, #3");                                  // F_GETFL
            emitter.instruction("mov x2, #0");                                  // unused third argument
            emitter.syscall(92);
            if plat.needs_cmp_before_error_branch() {
                emitter.instruction("cmp x0, #0");                              // Linux: a negative result means failure
            }
            emitter.instruction(&plat.branch_on_syscall_success("__rt_fdsa_getfl_ok")); // continue when F_GETFL worked
            emitter.instruction("b __rt_fdsa_done");                            // otherwise leave the stream as it is
            emitter.label("__rt_fdsa_getfl_ok");
            emitter.instruction(&format!("mov x9, #{append}"));                 // the O_APPEND flag bit
            emitter.instruction("orr x2, x0, x9");                              // add it to the current flags
            emitter.instruction("ldr x0, [sp, #0]");                            // the descriptor again
            emitter.instruction("mov x1, #4");                                  // F_SETFL
            emitter.syscall(92);
            emitter.label("__rt_fdsa_done");
            emitter.instruction("ldr x0, [sp, #0]");                            // answer the descriptor unchanged
            emitter.instruction("add sp, sp, #16");                             // release the scratch
            emitter.instruction("ret");                                         // return to the caller
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // preserve the register on the stack
            emitter.instruction("mov rbp, rsp");                                // move the value
            emitter.instruction("sub rsp, 16");                                 // adjust the value
            emitter.instruction("mov QWORD PTR [rbp - 8], rax");                // save the descriptor
            emitter.instruction("cmp rax, 0");                                  // a failed open answers a negative fd
            emitter.instruction("jl __rt_fdsa_done_x86");                       // nothing to set on it
            emitter.instruction("mov rdi, rax");                                // fcntl's first argument
            emitter.instruction("mov esi, 3");                                  // F_GETFL
            emitter.instruction("xor edx, edx");                                // unused third argument
            emitter.instruction("mov eax, 72");                                 // Linux x86_64 syscall 72 = fcntl
            emitter.instruction("syscall");                                     // perform the system call
            emitter.instruction("cmp rax, 0");                                  // compare against the expected value
            emitter.instruction("jl __rt_fdsa_done_x86");                       // leave the stream as it is
            emitter.instruction(&format!("or rax, {append}"));                  // add the O_APPEND flag bit
            emitter.instruction("mov rdx, rax");                                // the updated flags
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                // the descriptor again
            emitter.instruction("mov esi, 4");                                  // F_SETFL
            emitter.instruction("mov eax, 72");                                 // fcntl
            emitter.instruction("syscall");                                     // perform the system call
            emitter.label("__rt_fdsa_done_x86");
            emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                // answer the descriptor unchanged
            emitter.instruction("leave");                                       // leave operation
            emitter.instruction("ret");                                         // return to the caller
        }
    }
}
