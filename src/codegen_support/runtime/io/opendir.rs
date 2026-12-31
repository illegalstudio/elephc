//! Purpose:
//! Emits the `__rt_opendir` runtime helper, which opens a directory stream
//! through libc `opendir` and exposes its underlying descriptor, plus the
//! `__rt_opendir_warn` helper that sends php's failed-open warning.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - libc `opendir` yields a `DIR*`; `dirfd` recovers the raw descriptor that
//!   becomes the PHP directory stream resource value.
//! - The `DIR*` is recorded in the `_dir_handles` table keyed by descriptor so
//!   `readdir()`, `rewinddir()`, and `closedir()` can hand it back to libc.
//! - `__rt_opendir` warns `opendir(<path>): Failed to open directory: <strerror(errno)>` on a
//!   libc failure (#3200); `__rt_opendir_quiet` is the same open without the warning, for
//!   `dir()`, which warns under its own name.

use crate::codegen_support::{abi, compile_php_version, emit::Emitter, platform::Arch};
use crate::codegen_support::fd_tables::{self, FdTable};
use crate::codegen_support::runtime::io::include_open::{
    finish, load_errno, send, send_strerror, send_symbol,
};
use crate::codegen_support::runtime::portable::Asm;
use crate::php_version::PhpVersion;

use super::directory_object::text_length;

// `__rt_opendir_warn`: the path pointer/length, errno, and the strerror scratch slot.
const OW_PATH: usize = 8;
const OW_LENGTH: usize = 16;
const OW_ERRNO: usize = 24;
const OW_TEXT: usize = 32;
const OW_FRAME: usize = 48;

/// Emits `__rt_opendir_warn(path_ptr, path_len)`, which sends php-src's
/// `Warning: opendir(<path>): Failed to open directory: <strerror(errno)>` at the diagnostic
/// line the call site published, for a libc `opendir()` failure (#3200). From PHP 8.6 the
/// warning leaves the path out, as `dir()`'s does.
pub fn emit_opendir_warn(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: opendir_warn ---");
    emitter.label_global("__rt_opendir_warn");
    abi::emit_frame_prologue(emitter, OW_FRAME);
    let mut a = Asm::new(emitter, "__rt_opendir_warn");
    let [t1, ..] = a.t;
    let [pointer, length] = a.text;
    a.store(pointer, OW_PATH);
    a.store(length, OW_LENGTH);
    load_errno(&mut a, t1);
    a.store(t1, OW_ERRNO);
    send_symbol(&mut a, "_rt_opendir_warning_prefix", text_length("_rt_opendir_warning_prefix"));
    if compile_php_version() < PhpVersion::Php86 {
        a.load(pointer, OW_PATH);
        a.load(length, OW_LENGTH);
        send(&mut a, pointer, length);
    }
    send_symbol(&mut a, "_rt_opendir_warning_reason", text_length("_rt_opendir_warning_reason"));
    send_strerror(&mut a, OW_ERRNO, OW_TEXT);
    finish(&mut a);
    abi::emit_frame_restore(a.e, OW_FRAME);
    abi::emit_return(a.e);
}

/// Emits `__rt_opendir` (warns on a libc failure) and `__rt_opendir_quiet` (for `dir()`).
pub fn emit_opendir(emitter: &mut Emitter) {
    emit_opendir_variant(emitter, "__rt_opendir", true);
    emit_opendir_variant(emitter, "__rt_opendir_quiet", false);
}

/// One variant of the opendir helper.
/// Input:  AArch64 x1/x2 = directory path string
///         x86_64  rax/rdx = directory path string
/// Output: the directory descriptor, or -1 on failure
fn emit_opendir_variant(emitter: &mut Emitter, global: &str, warn: bool) {
    if emitter.target.arch == Arch::X86_64 {
        emit_opendir_linux_x86_64(emitter, global, warn);
        return;
    }

    let uw_fall = format!("{global}_uw_fall");
    let no_glob = format!("{global}_no_glob");
    let fail = format!("{global}_fail");

    emitter.blank();
    emitter.comment(&format!("--- runtime: {global} ---"));
    emitter.label_global(global);

    // -- userspace stream-wrapper probe (registered scheme://) --
    emitter.instruction("stp x29, x30, [sp, #-32]!");                           // probe frame, save fp/lr
    emitter.instruction("mov x29, sp");                                         // establish the probe frame pointer
    emitter.instruction("stp x1, x2, [sp, #16]");                               // save path ptr/len for the fall-through
    emitter.instruction("bl __rt_user_wrapper_opendir");                        // path in x1/x2 → fd | -1 | -2
    emitter.instruction("cmn x0, #2");                                          // is the result the "not a wrapper" sentinel (-2)?
    emitter.instruction(&format!("b.eq {uw_fall}"));                            // no registered scheme matched → fall through to libc
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the probe frame
    emitter.instruction("ret");                                                 // return the synthetic fd or false sentinel
    emitter.label(&uw_fall);
    emitter.instruction("ldp x1, x2, [sp, #16]");                               // restore the path ptr/len
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the probe frame

    // -- glob:// scheme probe before the libc opendir path --
    emitter.instruction("cmp x2, #7");                                          // "glob://" needs at least seven bytes
    emitter.instruction(&format!("b.lt {no_glob}"));                            // too short → fall through to libc opendir
    emitter.instruction("ldrb w9, [x1, #0]");                                   // load scheme byte 0
    emitter.instruction("cmp w9, #103");                                        // 'g'?
    emitter.instruction(&format!("b.ne {no_glob}"));                            // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #1]");                                   // load scheme byte 1
    emitter.instruction("cmp w9, #108");                                        // 'l'?
    emitter.instruction(&format!("b.ne {no_glob}"));                            // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #2]");                                   // load scheme byte 2
    emitter.instruction("cmp w9, #111");                                        // 'o'?
    emitter.instruction(&format!("b.ne {no_glob}"));                            // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #3]");                                   // load scheme byte 3
    emitter.instruction("cmp w9, #98");                                         // 'b'?
    emitter.instruction(&format!("b.ne {no_glob}"));                            // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #4]");                                   // load scheme byte 4
    emitter.instruction("cmp w9, #58");                                         // ':'?
    emitter.instruction(&format!("b.ne {no_glob}"));                            // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #5]");                                   // load scheme byte 5
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction(&format!("b.ne {no_glob}"));                            // not the glob scheme
    emitter.instruction("ldrb w9, [x1, #6]");                                   // load scheme byte 6
    emitter.instruction("cmp w9, #47");                                         // '/'?
    emitter.instruction(&format!("b.ne {no_glob}"));                            // not the glob scheme
    emitter.instruction("b __rt_opendir_glob");                                 // glob:// path: tail-call into the synthetic helper
    emitter.label(&no_glob);

    // -- set up stack frame --
    emitter.instruction("sub sp, sp, #48");                                     // frame for the saved registers, the DIR* and the path
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("str x1, [sp, #24]");                                   // save the path pointer for the failure warning
    emitter.instruction("str x2, [sp, #32]");                                   // save the path length for the failure warning

    // -- null-terminate the directory path --
    emitter.instruction("bl __rt_cstr");                                        // convert the path to a C string, x0 = C string

    // -- open the directory stream --
    emitter.bl_c("opendir");
    emitter.instruction(&format!("cbz x0, {fail}"));                           // a NULL DIR* means opendir failed
    emitter.instruction("str x0, [sp, #16]");                                   // save the DIR* across the dirfd call

    // -- recover the underlying descriptor with dirfd --
    emitter.bl_c("dirfd");
    emitter.instruction("sxtw x0, w0");                                         // normalize the C int descriptor before indexing the table

    // -- record the DIR* in the fd->DIR* table for readdir/closedir --
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::DirHandles, "x0", "x9");
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the DIR* handle
    emitter.instruction("str x10, [x9]");                                       // _dir_handles[fd] = DIR*
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("b __rt_ra_retire_fd");                                 // tail-call: retire stale per-fd state of the recycled fd, return x0

    emitter.label(&fail);
    if warn {
        emitter.instruction("ldr x1, [sp, #24]");                               // restore the path pointer for the warning
        emitter.instruction("ldr x2, [sp, #32]");                               // restore the path length for the warning
        emitter.instruction("bl __rt_opendir_warn");                             // php's "Failed to open directory" warning (#3200)
    }
    emitter.instruction("mov x0, #-1");                                         // -1 reports an opendir failure
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return the failure result
}

/// Emits the Linux x86_64 variant of the opendir runtime helper.
fn emit_opendir_linux_x86_64(emitter: &mut Emitter, global: &str, warn: bool) {
    let uw_fall = format!("{global}_uw_fall_x86");
    let no_glob = format!("{global}_no_glob_x86");
    let fail = format!("{global}_fail_x86");

    emitter.blank();
    emitter.comment(&format!("--- runtime: {global} ---"));
    emitter.label_global(global);

    // -- userspace stream-wrapper probe (registered scheme://) --
    emitter.instruction("push rbp");                                            // probe frame: preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the probe frame pointer
    emitter.instruction("sub rsp, 16");                                         // spill slot for the saved path
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save path ptr for the fall-through
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // save path len for the fall-through
    emitter.instruction("call __rt_user_wrapper_opendir");                      // path in rax/rdx → fd | -1 | -2
    emitter.instruction("cmp rax, -2");                                         // is the result the "not a wrapper" sentinel (-2)?
    emitter.instruction(&format!("je {uw_fall}"));                               // no registered scheme matched → fall through to libc
    emitter.instruction("add rsp, 16");                                         // release the probe frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the synthetic fd or false sentinel
    emitter.label(&uw_fall);
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // restore the path ptr
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // restore the path len
    emitter.instruction("add rsp, 16");                                         // release the probe frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer

    // -- glob:// scheme probe before the libc opendir path --
    emitter.instruction("cmp rdx, 7");                                          // "glob://" needs at least seven bytes
    emitter.instruction(&format!("jl {no_glob}"));                              // too short → fall through to libc opendir
    emitter.instruction("movzx ecx, BYTE PTR [rax + 0]");                       // load scheme byte 0
    emitter.instruction("cmp ecx, 103");                                        // 'g'?
    emitter.instruction(&format!("jne {no_glob}"));                             // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 1]");                       // load scheme byte 1
    emitter.instruction("cmp ecx, 108");                                        // 'l'?
    emitter.instruction(&format!("jne {no_glob}"));                             // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 2]");                       // load scheme byte 2
    emitter.instruction("cmp ecx, 111");                                        // 'o'?
    emitter.instruction(&format!("jne {no_glob}"));                             // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 3]");                       // load scheme byte 3
    emitter.instruction("cmp ecx, 98");                                         // 'b'?
    emitter.instruction(&format!("jne {no_glob}"));                             // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 4]");                       // load scheme byte 4
    emitter.instruction("cmp ecx, 58");                                         // ':'?
    emitter.instruction(&format!("jne {no_glob}"));                             // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 5]");                       // load scheme byte 5
    emitter.instruction("cmp ecx, 47");                                         // '/'?
    emitter.instruction(&format!("jne {no_glob}"));                             // not the glob scheme
    emitter.instruction("movzx ecx, BYTE PTR [rax + 6]");                       // load scheme byte 6
    emitter.instruction("cmp ecx, 47");                                         // '/'?
    emitter.instruction(&format!("jne {no_glob}"));                             // not the glob scheme
    emitter.instruction("jmp __rt_opendir_glob");                               // glob:// path: tail-call into the synthetic helper
    emitter.label(&no_glob);

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // spill slots for the DIR* handle and the path
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the path pointer for the failure warning
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the path length for the failure warning

    // -- null-terminate the directory path --
    emitter.instruction("call __rt_cstr");                                      // convert the path to a C string, rax = C string

    // -- open the directory stream --
    emitter.instruction("mov rdi, rax");                                        // C-string path argument for opendir
    emitter.bl_c("opendir");
    emitter.instruction("test rax, rax");                                       // a NULL DIR* means opendir failed
    emitter.instruction(&format!("jz {fail}"));                                // bail out on an opendir failure
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save the DIR* across the dirfd call

    // -- recover the underlying descriptor with dirfd --
    emitter.instruction("mov rdi, rax");                                        // DIR* argument for dirfd
    emitter.bl_c("dirfd");

    // -- record the DIR* in the fd->DIR* table for readdir/closedir --
    emitter.instruction("cdqe");                                                // normalize the C int descriptor before indexing the table
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::DirHandles, "rax", "r10");
    emitter.instruction("mov r9, QWORD PTR [rbp - 8]");                         // reload the DIR* handle
    emitter.instruction("mov QWORD PTR [r10], r9");                             // _dir_handles[fd] = DIR*
    emitter.instruction("add rsp, 32");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("mov rdi, rax");                                        // pass the new descriptor to the retire helper
    emitter.instruction("jmp __rt_ra_retire_fd");                               // tail-call: retire stale per-fd state of the recycled fd, return rax

    emitter.label(&fail);
    if warn {
        emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                    // restore the path pointer for the warning
        emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                   // restore the path length for the warning
        emitter.instruction("call __rt_opendir_warn");                          // php's "Failed to open directory" warning (#3200)
    }
    emitter.instruction("mov rax, -1");                                         // -1 reports an opendir failure
    emitter.instruction("add rsp, 32");                                         // release the frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the failure result
}
