//! Purpose:
//! Emits the `__rt_opendir` runtime helper, which opens a directory stream
//! through libc `opendir` and exposes its underlying descriptor.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - libc `opendir` yields a `DIR*`; `dirfd` recovers the raw descriptor that
//!   becomes the PHP directory stream resource value.
//! - The `DIR*` is recorded in the `_dir_handles` table keyed by descriptor so
//!   `readdir()`, `rewinddir()`, and `closedir()` can hand it back to libc.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch};
use crate::codegen_support::fd_tables::{self, FdTable};

/// opendir: open a directory stream and return its descriptor.
/// Input:  AArch64 x1/x2 = directory path string
///         x86_64  rax/rdx = directory path string
/// Output: the directory descriptor, or -1 on failure
pub fn emit_opendir(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_opendir_linux_x86_64(emitter);
        return;
    }

    emitter.blank();
    emitter.comment("--- runtime: opendir ---");
    emitter.label_global("__rt_opendir");
    emitter.instruction("mov x9, #0");                                          // reset the failure reason: libc errno unless a wrapper sets one
    abi::emit_store_reg_to_symbol(emitter, "x9", "_rt_opfail_code", 0);

    // -- userspace stream-wrapper probe (registered scheme://) --
    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // probe frame, save fp/lr
    emitter.instruction("mov x29, sp");                                         // establish the probe frame pointer
    emitter.instruction("stp x1, x2, [sp, #16]");                               // save path ptr/len for the fall-through
    emitter.instruction("bl __rt_user_wrapper_opendir");                        // path in x1/x2 → fd | -1 | -2
    emitter.instruction("cmn x0, #2");                                          // is the result the "not a wrapper" sentinel (-2)?
    emitter.instruction("b.eq __rt_opendir_uw_fall");                           // no registered scheme matched → fall through to libc
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the probe frame
    emitter.instruction("ret");                                                 // return the synthetic fd or false sentinel
    emitter.label("__rt_opendir_uw_fall");
    emitter.instruction("ldp x1, x2, [sp, #16]");                               // restore the path ptr/len
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the probe frame

    // -- a scheme the probe found decides the failure reason (x1=path, x2=len) --
    abi::emit_load_symbol_to_reg(emitter, "x9", "_rt_opfail_scheme_len", 0);   // probe stored the scheme length, 0 when no "://"
    emitter.instruction("cbz x9, __rt_opendir_no_glob");                        // no scheme separator → plain libc path, errno reason
    emitter.instruction("cmp x9, #3");                                          // "php" has a three-letter scheme
    emitter.instruction("b.ne __rt_opendir_not_php");                           // not a three-letter scheme → check glob below
    emitter.instruction("ldrb w10, [x1, #0]");                                  // scheme byte 0
    emitter.instruction("cmp w10, #112");                                       // 'p'?
    emitter.instruction("b.ne __rt_opendir_not_php");                           // not 'p' → not php://
    emitter.instruction("ldrb w10, [x1, #1]");                                  // scheme byte 1
    emitter.instruction("cmp w10, #104");                                       // 'h'?
    emitter.instruction("b.ne __rt_opendir_not_php");                           // not 'h' → not php://
    emitter.instruction("ldrb w10, [x1, #2]");                                  // scheme byte 2
    emitter.instruction("cmp w10, #112");                                       // 'p'?
    emitter.instruction("b.ne __rt_opendir_not_php");                           // not 'p' → not php://
    emitter.instruction("mov x10, #3");                                         // php:// has no directory opener: reason 3
    abi::emit_store_reg_to_symbol(emitter, "x10", "_rt_opfail_code", 0);        // publish reason 3
    emitter.instruction("sub sp, sp, #32");                                     // main frame the fail epilogue expects
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the frame pointer
    emitter.instruction("b __rt_opendir_fail");                                 // report the failure as "not implemented"
    emitter.label("__rt_opendir_not_php");
    emitter.instruction("cmp x9, #4");                                          // "glob" has a four-letter scheme
    emitter.instruction("b.ne __rt_opendir_unknown_scheme");                    // not four letters → unknown scheme
    emitter.instruction("ldrb w10, [x1, #0]");                                  // scheme byte 0
    emitter.instruction("cmp w10, #103");                                       // 'g'?
    emitter.instruction("b.ne __rt_opendir_unknown_scheme");                    // not 'g' → unknown scheme
    emitter.instruction("ldrb w10, [x1, #1]");                                  // scheme byte 1
    emitter.instruction("cmp w10, #108");                                       // 'l'?
    emitter.instruction("b.ne __rt_opendir_unknown_scheme");                    // not 'l' → unknown scheme
    emitter.instruction("ldrb w10, [x1, #2]");                                  // scheme byte 2
    emitter.instruction("cmp w10, #111");                                       // 'o'?
    emitter.instruction("b.ne __rt_opendir_unknown_scheme");                    // not 'o' → unknown scheme
    emitter.instruction("ldrb w10, [x1, #3]");                                  // scheme byte 3
    emitter.instruction("cmp w10, #98");                                        // 'b'?
    emitter.instruction("b.ne __rt_opendir_unknown_scheme");                    // not 'b' → unknown scheme
    emitter.instruction("b __rt_opendir_glob_check");                           // glob:// → the existing glob byte checks below
    emitter.label("__rt_opendir_unknown_scheme");
    emitter.instruction("mov x10, #4");                                         // unknown scheme: warn first, then the libc errno
    abi::emit_store_reg_to_symbol(emitter, "x10", "_rt_opfail_code", 0);        // publish reason 4
    emitter.instruction("b __rt_opendir_no_glob");                              // fall through to libc open, which fails with ENOENT

    // -- glob:// scheme probe before the libc opendir path --
    emitter.label("__rt_opendir_glob_check");
    emitter.instruction("cmp x2, #7");                                          // "glob://" needs at least seven bytes
    emitter.instruction("b.lt __rt_opendir_no_glob");                           // too short → fall through to libc opendir
    emitter.instruction("ldrb w9, [x1, #0]");                                   // load scheme byte 0
    emitter.instruction("cmp w9, #103");                                        // 'g'?
    emitter.instruction("b.ne __rt_opendir_no_glob");                           // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #1]");                                   // load scheme byte 1
    emitter.instruction("cmp w9, #108");                                        // 'l'?
    emitter.instruction("b.ne __rt_opendir_no_glob");                           // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #2]");                                   // load scheme byte 2
    emitter.instruction("cmp w9, #111");                                        // 'o'?
    emitter.instruction("b.ne __rt_opendir_no_glob");                           // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #3]");                                   // load scheme byte 3
    emitter.instruction("cmp w9, #98");                                         // 'b'?
    emitter.instruction("b.ne __rt_opendir_no_glob");                           // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #4]");                                   // load scheme byte 4
    emitter.instruction("cmp w9, #58");                                         // ':'?
    emitter.instruction("b.ne __rt_opendir_no_glob");                           // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #5]");                                   // load scheme byte 5
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_opendir_no_glob");                           // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #6]");                                   // load scheme byte 6
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction("b.ne __rt_opendir_no_glob");                           // not the glob scheme
    emitter.instruction("b __rt_opendir_glob");                                 // glob:// path: tail-call into the synthetic helper
    emitter.label("__rt_opendir_no_glob");

    // -- set up stack frame --
    emitter.instruction("sub sp, sp, #32");                                     // frame for the saved registers and the DIR* slot
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer

    // -- null-terminate the directory path --
    emitter.instruction("bl __rt_cstr");                                        // convert the path to a C string, x0 = C string

    // -- open the directory stream --
    emitter.bl_c("opendir");
    emitter.instruction("cbz x0, __rt_opendir_fail");                           // a NULL DIR* means opendir failed
    emitter.instruction("str x0, [sp, #16]");                                   // save the DIR* across the dirfd call

    // -- recover the underlying descriptor with dirfd --
    emitter.bl_c("dirfd");
    emitter.instruction("sxtw x0, w0");                                         // normalize the C int descriptor before indexing the table

    // -- record the DIR* in the fd->DIR* table for readdir/closedir --
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::DirHandles, "x0", "x9");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the DIR* handle
    emitter.instruction("str x10, [x9]");                                       // _dir_handles[fd] = DIR*
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("b __rt_ra_retire_fd");                                 // tail-call: retire stale per-fd state of the recycled fd, return x0

    emitter.label("__rt_opendir_fail");
    emitter.instruction("mov x0, #-1");                                         // -1 reports an opendir failure
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("ret");                                                 // return the failure result
}

/// Emits the Linux x86_64 stream runtime helper for opendir.
fn emit_opendir_linux_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: opendir ---");
    emitter.label_global("__rt_opendir");
    emitter.instruction("xor r11, r11");                                        // reset the failure reason: libc errno unless a wrapper sets one
    abi::emit_store_reg_to_symbol(emitter, "r11", "_rt_opfail_code", 0);

    // -- userspace stream-wrapper probe (registered scheme://) --
    emitter.instruction("push rbp");                                            // probe frame: preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the probe frame pointer
    emitter.instruction("sub rsp, 16");                                         // spill slot for the saved path
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save path ptr for the fall-through
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save path len for the fall-through
    emitter.instruction("call __rt_user_wrapper_opendir");                      // path in rax/rdx → fd | -1 | -2
    emitter.instruction("cmp rax, -2");                                         // is the result the "not a wrapper" sentinel (-2)?
    emitter.instruction("je __rt_opendir_uw_fall_x86");                         // no registered scheme matched → fall through to libc
    emitter.instruction("add rsp, 16");                                         // release the probe frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the synthetic fd or false sentinel
    emitter.label("__rt_opendir_uw_fall_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // restore the path ptr
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // restore the path len
    emitter.instruction("add rsp, 16");                                         // release the probe frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer

    // -- a scheme the probe found decides the failure reason (rax=path, rdx=len) --
    abi::emit_load_symbol_to_reg(emitter, "r9", "_rt_opfail_scheme_len", 0);   // probe stored the scheme length, 0 when no "://"
    emitter.instruction("test r9, r9");                                         // any scheme separator?
    emitter.instruction("jz __rt_opendir_no_glob_x86");                         // no scheme separator → plain libc path, errno reason
    emitter.instruction("cmp r9, 3");                                           // "php" has a three-letter scheme
    emitter.instruction("jne __rt_opendir_not_php_x86");                        // not a three-letter scheme → check glob below
    emitter.instruction("movzx r10d, BYTE PTR [rax + 0]");                      // scheme byte 0
    emitter.instruction("cmp r10b, 112");                                       // 'p'?
    emitter.instruction("jne __rt_opendir_not_php_x86");                        // not 'p' → not php://
    emitter.instruction("movzx r10d, BYTE PTR [rax + 1]");                      // scheme byte 1
    emitter.instruction("cmp r10b, 104");                                       // 'h'?
    emitter.instruction("jne __rt_opendir_not_php_x86");                        // not 'h' → not php://
    emitter.instruction("movzx r10d, BYTE PTR [rax + 2]");                      // scheme byte 2
    emitter.instruction("cmp r10b, 112");                                       // 'p'?
    emitter.instruction("jne __rt_opendir_not_php_x86");                        // not 'p' → not php://
    emitter.instruction("mov r10, 3");                                          // php:// has no directory opener: reason 3
    abi::emit_store_reg_to_symbol(emitter, "r10", "_rt_opfail_code", 0);        // publish reason 3
    emitter.instruction("push rbp");                                            // main frame the fail epilogue expects
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction("sub rsp, 16");                                         // spill slot, as the libc path does
    emitter.instruction("jmp __rt_opendir_fail_x86");                           // report the failure as "not implemented"
    emitter.label("__rt_opendir_not_php_x86");
    emitter.instruction("cmp r9, 4");                                           // "glob" has a four-letter scheme
    emitter.instruction("jne __rt_opendir_unknown_x86");                        // not four letters → unknown scheme
    emitter.instruction("movzx r10d, BYTE PTR [rax + 0]");                      // scheme byte 0
    emitter.instruction("cmp r10b, 103");                                       // 'g'?
    emitter.instruction("jne __rt_opendir_unknown_x86");                        // not 'g' → unknown scheme
    emitter.instruction("movzx r10d, BYTE PTR [rax + 1]");                      // scheme byte 1
    emitter.instruction("cmp r10b, 108");                                       // 'l'?
    emitter.instruction("jne __rt_opendir_unknown_x86");                        // not 'l' → unknown scheme
    emitter.instruction("movzx r10d, BYTE PTR [rax + 2]");                      // scheme byte 2
    emitter.instruction("cmp r10b, 111");                                       // 'o'?
    emitter.instruction("jne __rt_opendir_unknown_x86");                        // not 'o' → unknown scheme
    emitter.instruction("movzx r10d, BYTE PTR [rax + 3]");                      // scheme byte 3
    emitter.instruction("cmp r10b, 98");                                        // 'b'?
    emitter.instruction("jne __rt_opendir_unknown_x86");                        // not 'b' → unknown scheme
    emitter.instruction("jmp __rt_opendir_glob_check_x86");                     // glob:// → the existing glob byte checks below
    emitter.label("__rt_opendir_unknown_x86");
    emitter.instruction("mov r10, 4");                                          // unknown scheme: warn first, then the libc errno
    abi::emit_store_reg_to_symbol(emitter, "r10", "_rt_opfail_code", 0);        // publish reason 4
    emitter.instruction("jmp __rt_opendir_no_glob_x86");                        // fall through to libc open, which fails with ENOENT

    // -- glob:// scheme probe before the libc opendir path --
    emitter.label("__rt_opendir_glob_check_x86");
    emitter.instruction("cmp rdx, 7");                                          // "glob://" needs at least seven bytes
    emitter.instruction("jl __rt_opendir_no_glob_x86");                         // too short → fall through to libc opendir
    emitter.instruction("movzx ecx, BYTE PTR [rax + 0]");                       // load scheme byte 0
    emitter.instruction("cmp ecx, 103");                                        // 'g'?
    emitter.instruction("jne __rt_opendir_no_glob_x86");                        // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 1]");                       // load scheme byte 1
    emitter.instruction("cmp ecx, 108");                                        // 'l'?
    emitter.instruction("jne __rt_opendir_no_glob_x86");                        // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 2]");                       // load scheme byte 2
    emitter.instruction("cmp ecx, 111");                                        // 'o'?
    emitter.instruction("jne __rt_opendir_no_glob_x86");                        // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 3]");                       // load scheme byte 3
    emitter.instruction("cmp ecx, 98");                                         // 'b'?
    emitter.instruction("jne __rt_opendir_no_glob_x86");                        // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 4]");                       // load scheme byte 4
    emitter.instruction("cmp ecx, 58");                                         // ':'?
    emitter.instruction("jne __rt_opendir_no_glob_x86");                        // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 5]");                       // load scheme byte 5
    emitter.instruction("cmp ecx, 47");                                         // '/'?
    emitter.instruction("jne __rt_opendir_no_glob_x86");                        // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 6]");                       // load scheme byte 6
    emitter.instruction("cmp ecx, 47");                                         // '/'?
    emitter.instruction("jne __rt_opendir_no_glob_x86");                        // not the glob scheme
    emitter.instruction("jmp __rt_opendir_glob");                               // glob:// path: tail-call into the synthetic helper
    emitter.label("__rt_opendir_no_glob_x86");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 16");                                         // reserve a spill slot for the DIR* handle

    // -- null-terminate the directory path --
    emitter.instruction("call __rt_cstr");                                      // convert the path to a C string, rax = C string

    // -- open the directory stream --
    emitter.instruction("mov rdi, rax");                                        // C-string path argument for opendir
    emitter.bl_c("opendir");
    emitter.instruction("test rax, rax");                                       // a NULL DIR* means opendir failed
    emitter.instruction("jz __rt_opendir_fail_x86");                            // bail out on an opendir failure
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the DIR* across the dirfd call

    // -- recover the underlying descriptor with dirfd --
    emitter.instruction("mov rdi, rax");                                        // DIR* argument for dirfd
    emitter.bl_c("dirfd");

    // -- record the DIR* in the fd->DIR* table for readdir/closedir --
    emitter.instruction("cdqe");                                                // normalize the C int descriptor before indexing the table
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::DirHandles, "rax", "r10");
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the DIR* handle
    emitter.instruction("mov QWORD PTR [r10], r9");                             // _dir_handles[fd] = DIR*
    emitter.instruction("add rsp, 16");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("mov rdi, rax");                                        // pass the new descriptor to the retire helper
    emitter.instruction("jmp __rt_ra_retire_fd");                               // tail-call: retire stale per-fd state of the recycled fd, return rax

    emitter.label("__rt_opendir_fail_x86");
    emitter.instruction("mov rax, -1");                                         // -1 reports an opendir failure
    emitter.instruction("add rsp, 16");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the failure result
}
