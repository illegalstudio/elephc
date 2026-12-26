//! Purpose:
//! Emits stream-extension runtime helpers (`__rt_fgetc`, `__rt_readfile`,
//! `__rt_fpassthru`, `__rt_flock`, `__rt_tmpfile`).
//! Bridges PHP stream-side builtins to libc/syscalls for ARM64 (Darwin/Linux)
//! and Linux x86_64.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()`.
//!
//! Key details:
//! - `__rt_fgetc` tail-calls `__rt_fread` with length = 1.
//! - `__rt_readfile`/`__rt_fpassthru` use a stack buffer and `read`+`write`
//!   loops; read paths must check Darwin's carry-flag error signaling before
//!   comparing byte counts.
//! - `__rt_flock` translates the PHP `LOCK_UN` value (3) to the POSIX value (8)
//!   while preserving the `LOCK_NB` flag bit.
//! - `__rt_tmpfile` returns the raw fd in x0/rax (-1 on failure); the codegen
//!   wrapper boxes it as resource/false via `__rt_mixed_from_value`.

use crate::codegen_support::{
    abi,
    emit::Emitter,
    platform::{Arch, Platform},
};
use crate::codegen_support::fd_tables::{self, FdTable};
use elephc_memoir::buffers::native_fd_owner::{NativeFdOwner, NativeTlsFdOwner};

/// Opens a local file, streams it to stdout and retires its descriptor on every exit.
fn emit_native_readfile(emitter: &mut Emitter) {
    const FAIL_OPEN: &str = "__rt_readfile_fail";
    const OPENED: &str = "__rt_readfile_open_ok";
    const LOOP: &str = "__rt_readfile_loop";
    const FAIL_READ: &str = "__rt_readfile_read_error";
    const READ: &str = "__rt_readfile_read_ok";
    const DONE: &str = "__rt_readfile_done";
    const RETURN: &str = "__rt_readfile_return";
    const TOTAL: usize = NativeFdOwner::BYTES;
    const BUFFER: usize = TOTAL + 16;

    let target = emitter.target;
    let (capacity, total) = match target.arch {
        Arch::AArch64 => (1024, "x9"),
        Arch::X86_64 => (4096, "r8"),
    };
    let frame = BUFFER + capacity + 16;
    let result = abi::int_result_reg(emitter);
    let fd = abi::int_arg_reg_name(target, 0);
    let bytes = abi::int_arg_reg_name(target, 1);
    let length = abi::int_arg_reg_name(target, 2);

    emitter.blank();
    emitter.comment("--- runtime: readfile ---");
    emitter.label_global("__rt_readfile");
    abi::emit_frame_prologue(emitter, frame);
    abi::emit_call_label(emitter, "__rt_cstr");
    if fd != result {
        abi::emit_reg_move(emitter, fd, result);
    }
    abi::emit_load_int_immediate(emitter, bytes, 0);
    abi::emit_load_int_immediate(emitter, length, 0);
    match target.arch {
        Arch::AArch64 => {
            emitter.syscall(5);
            if emitter.platform.needs_cmp_before_error_branch() {
                emitter.instruction("cmp x0, #0");                              // Linux reports a signed error result
            }
            emitter.instruction(&emitter.platform.branch_on_syscall_success(OPENED)); // Darwin tests carry, Linux tests the result
            abi::emit_jump(emitter, FAIL_OPEN);
        }
        Arch::X86_64 => {
            emitter.instruction("xor eax, eax");                                // pass zero vector arguments to variadic open
            emitter.bl_c("open");
            emitter.instruction("test eax, eax");                               // open returns a signed C int
            emitter.instruction(&format!("js {FAIL_OPEN}"));                    // preserve the open-failure sentinel
            emitter.instruction("cdqe");                                        // normalize the descriptor to a native word
        }
    }
    emitter.label(OPENED);
    NativeFdOwner::emit_adopt(emitter);
    abi::emit_load_int_immediate(emitter, total, 0);
    abi::emit_store_to_sp(emitter, total, TOTAL);

    emitter.label(LOOP);
    NativeFdOwner::emit_load_fd(emitter);
    abi::emit_temporary_stack_address(emitter, bytes, BUFFER);
    abi::emit_load_int_immediate(emitter, length, capacity as i64);
    match target.arch {
        Arch::AArch64 => {
            emitter.syscall(3);
            if emitter.platform.needs_cmp_before_error_branch() {
                emitter.instruction("cmp x0, #0");                              // Linux reports a signed error result
            }
            emitter.instruction(&emitter.platform.branch_on_syscall_success(READ)); // Darwin tests carry, Linux tests the result
            abi::emit_jump(emitter, FAIL_READ);
        }
        Arch::X86_64 => {
            emitter.bl_c("read");
            emitter.instruction("test rax, rax");                               // inspect the signed byte count
            emitter.instruction(&format!("js {FAIL_READ}"));                    // close the descriptor after a read error
        }
    }
    emitter.label(READ);
    abi::emit_branch_if_int_result_zero(emitter, DONE);
    abi::emit_load_temporary_stack_slot(emitter, total, TOTAL);
    match target.arch {
        Arch::AArch64 => emitter.instruction("add x9, x9, x0"),                 // account for this chunk before output may throw
        Arch::X86_64 => emitter.instruction("add r8, rax"),                     // account for this chunk before output may throw
    }
    abi::emit_store_to_sp(emitter, total, TOTAL);
    abi::emit_reg_move(emitter, length, result);
    abi::emit_temporary_stack_address(emitter, bytes, BUFFER);
    abi::emit_call_label(emitter, "__rt_vd_write");
    abi::emit_jump(emitter, LOOP);

    emitter.label(DONE);
    NativeFdOwner::emit_close(emitter);
    abi::emit_load_temporary_stack_slot(emitter, result, TOTAL);
    abi::emit_jump(emitter, RETURN);

    emitter.label(FAIL_READ);
    NativeFdOwner::emit_close(emitter);
    abi::emit_load_int_immediate(emitter, result, -1);
    abi::emit_jump(emitter, RETURN);

    emitter.label(FAIL_OPEN);
    abi::emit_load_int_immediate(emitter, result, -2);
    emitter.label(RETURN);
    abi::emit_frame_restore(emitter, frame);
    abi::emit_return(emitter);
    NativeFdOwner::emit_cleanup(emitter);
    NativeTlsFdOwner::emit_cleanup(emitter);
}

/// Emits stream-extension runtime helpers for the current target.
///
/// Dispatches to `emit_streams_ext_linux_x86_64` when targeting x86_64 Linux;
/// otherwise emits ARM64 helpers for all other targets (Darwin, Linux ARM64).
///
/// ARM64 helpers emitted: `__rt_fgetc`, `__rt_readfile`, `__rt_fpassthru`, `__rt_flock`, `__rt_tmpfile`.
pub fn emit_streams_ext(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_streams_ext_linux_x86_64(emitter);
        return;
    }

    // ================================================================
    // __rt_fgetc: read one byte from an fd.
    // Input:  x0 = fd
    // Output: x1/x2 = result string (length 0 on EOF, length 1 otherwise)
    // ================================================================
    emitter.blank();
    emitter.raw("    .p2align 2");                                              // ensure 4-byte alignment after preceding runtime literals
    emitter.comment("--- runtime: fgetc ---");
    emitter.label_global("__rt_fgetc");
    emitter.instruction("mov x1, #1");                                          // read at most one byte
    emitter.instruction("b __rt_fread");                                        // tail-call into fread; the return values land in x1/x2 directly

    emit_native_readfile(emitter);

    // ================================================================
    // __rt_fpassthru: copy remaining contents of an open fd to stdout.
    // Input:  x0 = fd
    // Output: x0 = total bytes copied
    // Frame: 1 KiB buffer, borrowed descriptor, and byte count.
    // ================================================================
    let buf_size = 1024usize;
    let buf_off = 32usize;
    let frame_size = ((buf_off + buf_size) + 15) & !15;
    let save_off = 0usize;
    let fd_off = 16usize;
    let total_off = 24usize;

    emitter.blank();
    emitter.raw("    .p2align 2");                                              // ensure 4-byte alignment for the next runtime helper
    emitter.comment("--- runtime: fpassthru ---");
    emitter.label_global("__rt_fpassthru");
    emitter.instruction(&format!("sub sp, sp, #{}", frame_size));               // allocate frame + read buffer
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", save_off));         // save frame pointer and return address (low offset for imm range)
    emitter.instruction("mov x29, sp");                                         // establish new frame pointer
    emitter.instruction(&format!("str x0, [sp, #{}]", fd_off));                 // save fd
    emitter.instruction(&format!("str xzr, [sp, #{}]", total_off));             // total bytes = 0

    emitter.label("__rt_fpassthru_loop");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", fd_off));                 // reload fd
    emitter.instruction("bl __rt_ra_active");                                   // filtered or buffered stream?
    emitter.instruction("cbz x0, __rt_fpassthru_raw");                          // plain stream: read the descriptor directly
    emitter.instruction(&format!("ldr x0, [sp, #{}]", fd_off));                 // reload fd
    emitter.instruction(&format!("add x1, sp, #{}", buf_off));                  // buffer pointer
    emitter.instruction(&format!("mov x2, #{}", buf_size));                     // chunk size
    emitter.instruction("bl __rt_ra_read_into");                                // x0 = filtered bytes copied (0 at EOF)
    emitter.instruction("b __rt_fpassthru_read_ok");                            // write them like a raw chunk
    emitter.label("__rt_fpassthru_raw");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", fd_off));                 // reload fd
    emitter.instruction(&format!("add x1, sp, #{}", buf_off));                  // buffer pointer
    emitter.instruction(&format!("mov x2, #{}", buf_size));                     // chunk size
    emitter.syscall(3);                                                         // read(fd, buf, count)
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: negative read result means failure
    }
    emitter.instruction(&emitter.platform.branch_on_syscall_success("__rt_fpassthru_read_ok")); // continue only when read succeeded
    emitter.instruction("b __rt_fpassthru_read_error");                         // read failed → return -1
    emitter.label("__rt_fpassthru_read_ok");
    emitter.instruction("cmp x0, #0");                                          // bytes read?
    emitter.instruction("b.eq __rt_fpassthru_done");                            // EOF → stop
    emitter.instruction("mov x9, x0");                                          // preserve byte count
    emitter.instruction(&format!("ldr x10, [sp, #{}]", total_off));             // current total
    emitter.instruction("add x10, x10, x9");                                    // accumulate total
    emitter.instruction(&format!("str x10, [sp, #{}]", total_off));             // persist total
    emitter.instruction(&format!("add x1, sp, #{}", buf_off));                  // buffer pointer
    emitter.instruction("mov x2, x9");                                          // length
    emitter.instruction("bl __rt_vd_write");                                    // write x1/x2 through the ob/web-aware stdout sink (register-preserving)
    emitter.instruction("b __rt_fpassthru_loop");                               // continue

    emitter.label("__rt_fpassthru_done");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", fd_off));                 // reload fd so feof() observes that passthru reached EOF
    fd_tables::emit_publish_fd_byte_immediate(emitter, FdTable::EofFlags, "x9", 1, "x10", "w11");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", total_off));              // total bytes copied
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));         // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", frame_size));               // deallocate frame
    emitter.instruction("ret");                                                 // return total bytes

    emitter.label("__rt_fpassthru_read_error");
    emitter.instruction(&format!("ldr x9, [sp, #{}]", fd_off));                 // reload fd so feof() observes the exhausted error state
    fd_tables::emit_publish_fd_byte_immediate(emitter, FdTable::EofFlags, "x9", 1, "x10", "w11");
    emitter.instruction("mov x0, #-1");                                         // read failure sentinel, matching PHP's -1 byte count
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_off));         // restore frame pointer and return address (read-error path)
    emitter.instruction(&format!("add sp, sp, #{}", frame_size));               // deallocate frame (read-error path)
    emitter.instruction("ret");                                                 // return read failure sentinel

    // ================================================================
    // __rt_flock: libc flock(fd, op).
    // Input:  x0 = fd, x1 = lock op using the PHP numbering
    //         (LOCK_SH=1, LOCK_EX=2, LOCK_UN=3, LOCK_NB=4).
    // Output: x0 = 1 on success, 0 on failure
    //
    // Translates the PHP LOCK_UN value (3) to the POSIX flock value (8)
    // while preserving the LOCK_NB flag bit.
    // ================================================================
    emitter.blank();
    emitter.raw("    .p2align 2");                                              // ensure 4-byte alignment for the next runtime helper
    emitter.comment("--- runtime: flock ---");
    emitter.label_global("__rt_flock");
    emitter.instruction("sub sp, sp, #16");                                     // allocate minimal frame
    emitter.instruction("stp x29, x30, [sp]");                                  // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish new frame pointer
    emitter.instruction("and x9, x1, #4");                                      // x9 = LOCK_NB bit
    emitter.instruction("and x10, x1, #3");                                     // x10 = base op (1, 2, or 3)
    emitter.instruction("cmp x10, #3");                                         // is base op LOCK_UN (PHP value 3)?
    emitter.instruction("b.ne __rt_flock_done_translate");                      // not LOCK_UN: keep base value as-is
    emitter.instruction("mov x10, #8");                                         // POSIX LOCK_UN = 8
    emitter.label("__rt_flock_done_translate");
    emitter.instruction("orr x1, x10, x9");                                     // recombine LOCK_NB flag with translated base
    emitter.bl_c("flock");                                                      // libc flock(fd, op)
    emitter.instruction("cmp w0, #0");                                          // did libc flock() succeed?
    emitter.instruction("b.ne __rt_flock_fail");                                // failed lock attempt: inspect errno for would-block state
    emitter.instruction("mov x1, #0");                                          // would_block output = false on success
    emitter.instruction("mov x0, #1");                                          // flock() returns true on success
    emitter.instruction("b __rt_flock_return");                                 // skip errno inspection after successful flock()
    emitter.label("__rt_flock_fail");
    let errno_func = match emitter.platform {
        Platform::MacOS => "__error",
        Platform::Linux => "__errno_location",
        Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
    };
    let would_block_errno = match emitter.platform {
        Platform::MacOS => 35,
        Platform::Linux => 11,
        Platform::Windows => panic!("Windows target is not yet supported (see issue #379)"),
    };
    emitter.bl_c(errno_func);                                                    // fetch thread-local errno storage after flock() failure
    emitter.instruction("ldr w9, [x0]");                                        // load errno value set by libc flock()
    emitter.instruction(&format!("cmp w9, #{}", would_block_errno));            // compare errno with EWOULDBLOCK/EAGAIN for this platform
    emitter.instruction("cset x1, eq");                                         // would_block output = true only for nonblocking lock contention
    emitter.instruction("mov x0, #0");                                          // flock() returns false on failure
    emitter.label("__rt_flock_return");
    emitter.instruction("ldp x29, x30, [sp]");                                  // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // deallocate frame
    emitter.instruction("ret");                                                 // return predicate

    // ================================================================
    // __rt_tmpfile: create an anonymous temp file.
    // Input:  none
    // Output: x0 = fd (or -1 on failure)
    // Frame:
    //   sp+ 0  : 32-byte template buffer (more than enough for /tmp/elephc-XXXXXX)
    //   sp+32  : x29 / x30
    // ================================================================
    let tmpl_buf = 32usize;
    let tmpl_save = tmpl_buf;
    let tmpl_frame = tmpl_buf + 16;
    emitter.blank();
    emitter.raw("    .p2align 2");                                              // ensure 4-byte alignment for the next runtime helper
    emitter.comment("--- runtime: tmpfile ---");
    emitter.label_global("__rt_tmpfile");
    emitter.instruction(&format!("sub sp, sp, #{}", tmpl_frame));               // allocate frame + template buffer
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", tmpl_save));        // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", tmpl_save));               // establish new frame pointer
    abi::emit_symbol_address(emitter, "x9", "_tmpfile_template");               // load page of the template literal
    emitter.instruction("ldp x10, x11, [x9]");                                  // load 16 bytes of the template
    emitter.instruction("stp x10, x11, [sp]");                                  // copy first 16 bytes onto the stack template
    emitter.instruction("ldr x10, [x9, #16]");                                  // load the remaining bytes (≤ 8) of the template
    emitter.instruction("str x10, [sp, #16]");                                  // copy the trailing bytes onto the stack template

    emitter.instruction("add x0, sp, #0");                                      // mkstemp template argument
    emitter.bl_c("mkstemp");                                                    // libc mkstemp() → fd (or -1)
    emitter.instruction("cmp w0, #0");                                          // did mkstemp return a negative C int?
    emitter.instruction("b.lt __rt_tmpfile_fail");                              // mkstemp failed
    emitter.instruction("sxtw x0, w0");                                         // normalize the C int fd into the runtime's 64-bit descriptor value
    emitter.instruction("str x0, [sp, #24]");                                   // preserve fd on the stack across the unlink call (x9–x15 are caller-saved)
    emitter.instruction("add x0, sp, #0");                                      // unlink path argument (the now-resolved template)
    emitter.bl_c("unlink");                                                     // libc unlink — file auto-deletes when fd closes
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload fd as the return value
    fd_tables::emit_clear_fd_byte(emitter, FdTable::EofFlags, "x0", "x9", "x10");
    fd_tables::emit_clear_fd_byte(emitter, FdTable::PhpWrapperFds, "x0", "x9", "x10");
    fd_tables::emit_clear_fd_byte(emitter, FdTable::StreamOrigin, "x0", "x9", "x10");
    emitter.instruction("bl __rt_ra_retire_fd");                                // a recycled fd number must not serve stale filtered bytes
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", tmpl_save));        // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", tmpl_frame));               // deallocate frame
    emitter.instruction("ret");                                                 // return fd

    emitter.label("__rt_tmpfile_fail");
    emitter.instruction("mov x0, #-1");                                         // tmpfile failure sentinel
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", tmpl_save));        // restore frame pointer and return address (failure path)
    emitter.instruction(&format!("add sp, sp, #{}", tmpl_frame));               // deallocate frame (failure path)
    emitter.instruction("ret");                                                 // return -1
}

/// Emits x86_64 Linux stream-extension runtime helpers (`__rt_fgetc`, `__rt_readfile`,
/// `__rt_fpassthru`, `__rt_flock`, `__rt_tmpfile`).
///
/// Called from `emit_streams_ext` when `emitter.target.arch == Arch::X86_64`.
fn emit_streams_ext_linux_x86_64(emitter: &mut Emitter) {
    // -- fgetc --
    emitter.blank();
    emitter.comment("--- runtime: fgetc ---");
    emitter.label_global("__rt_fgetc");
    emitter.instruction("mov rsi, 1");                                          // length = 1 (__rt_fread x86_64 ABI: rdi=fd, rsi=length)
    emitter.instruction("jmp __rt_fread");                                      // tail-call fread

    let buf_size = 4096usize;

    emit_native_readfile(emitter);

    // -- fpassthru --
    emitter.blank();
    emitter.comment("--- runtime: fpassthru ---");
    emitter.label_global("__rt_fpassthru");
    emitter.instruction("push rbp");                                            // preserve caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish stable frame base
    emitter.instruction(&format!("sub rsp, {}", buf_size + 16));                // reserve frame for buffer + counter
    emitter.instruction("mov QWORD PTR [rbp - 8], rax");                        // save fd
    emitter.instruction("mov QWORD PTR [rbp - 16], 0");                         // total bytes copied = 0

    emitter.label("__rt_fpassthru_loop_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd
    emitter.instruction("call __rt_ra_active");                                 // filtered or buffered stream?
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd
    emitter.instruction(&format!("lea rsi, [rbp - {}]", buf_size + 16));        // buffer
    emitter.instruction(&format!("mov rdx, {}", buf_size));                     // count
    emitter.instruction("test rax, rax");                                       // plain stream?
    emitter.instruction("jz __rt_fpassthru_raw_x86");                           // read the descriptor directly
    emitter.instruction("call __rt_ra_read_into");                              // rax = filtered bytes copied (0 at EOF)
    emitter.instruction("jmp __rt_fpassthru_got_x86");                          // write them like a raw chunk
    emitter.label("__rt_fpassthru_raw_x86");
    emitter.instruction("call read");                                           // libc read
    emitter.label("__rt_fpassthru_got_x86");
    emitter.instruction("cmp rax, 0");                                          // bytes?
    emitter.instruction("jl __rt_fpassthru_read_error_x86");                    // read failure → return PHP's -1 byte count
    emitter.instruction("je __rt_fpassthru_done_x86");                          // EOF → stop
    emitter.instruction("add QWORD PTR [rbp - 16], rax");                       // accumulate total bytes copied
    emitter.instruction("mov rdx, rax");                                        // count to write
    emitter.instruction(&format!("lea rsi, [rbp - {}]", buf_size + 16));        // buffer
    emitter.instruction("call __rt_vd_write");                                  // write rsi/rdx through the ob/web-aware stdout sink (register-preserving)
    emitter.instruction("jmp __rt_fpassthru_loop_x86");                         // continue

    emitter.label("__rt_fpassthru_done_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload fd so feof() observes that passthru reached EOF
    fd_tables::emit_publish_fd_byte_immediate(emitter, FdTable::EofFlags, "r10", 1, "r11", "r9d");
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // return total
    emitter.instruction(&format!("add rsp, {}", buf_size + 16));                // release frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return total

    emitter.label("__rt_fpassthru_read_error_x86");
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload fd so feof() observes the exhausted error state
    fd_tables::emit_publish_fd_byte_immediate(emitter, FdTable::EofFlags, "r10", 1, "r11", "r9d");
    emitter.instruction("mov rax, -1");                                         // read failure sentinel, matching PHP's -1 byte count
    emitter.instruction(&format!("add rsp, {}", buf_size + 16));                // release frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return read failure sentinel

    // -- flock --
    emitter.blank();
    emitter.comment("--- runtime: flock ---");
    emitter.label_global("__rt_flock");
    emitter.instruction("push rbp");                                            // preserve caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish frame
    emitter.instruction("mov rdi, rax");                                        // fd
    emitter.instruction("mov r8, rdx");                                         // copy op for masking
    emitter.instruction("and r8, 4");                                           // r8 = LOCK_NB bit
    emitter.instruction("and rdx, 3");                                          // rdx = base op (1/2/3)
    emitter.instruction("cmp rdx, 3");                                          // LOCK_UN?
    emitter.instruction("jne __rt_flock_done_translate_x86");                   // not LOCK_UN
    emitter.instruction("mov rdx, 8");                                          // POSIX LOCK_UN = 8
    emitter.label("__rt_flock_done_translate_x86");
    emitter.instruction("or rdx, r8");                                          // recombine LOCK_NB flag
    emitter.instruction("mov rsi, rdx");                                        // op into secondary libc arg
    emitter.instruction("call flock");                                          // libc flock(fd, op)
    emitter.instruction("cmp eax, 0");                                          // did libc flock() succeed?
    emitter.instruction("jne __rt_flock_fail_x86");                             // failed lock attempt: inspect errno for would-block state
    emitter.instruction("xor edx, edx");                                        // would_block output = false on success
    emitter.instruction("mov eax, 1");                                          // flock() returns true on success
    emitter.instruction("jmp __rt_flock_return_x86");                           // skip errno inspection after successful flock()
    emitter.label("__rt_flock_fail_x86");
    emitter.instruction("call __errno_location");                               // fetch thread-local errno storage after flock() failure
    emitter.instruction("mov r10d, DWORD PTR [rax]");                           // load errno value set by libc flock()
    emitter.instruction("cmp r10d, 11");                                        // compare errno with Linux EWOULDBLOCK/EAGAIN
    emitter.instruction("sete dl");                                             // would_block byte = true only for nonblocking lock contention
    emitter.instruction("movzx edx, dl");                                       // widen would_block output into rdx
    emitter.instruction("xor eax, eax");                                        // flock() returns false on failure
    emitter.label("__rt_flock_return_x86");
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return predicate

    // -- tmpfile --
    emitter.blank();
    emitter.comment("--- runtime: tmpfile ---");
    emitter.label_global("__rt_tmpfile");
    emitter.instruction("push rbp");                                            // preserve caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish frame
    emitter.instruction("sub rsp, 48");                                         // reserve template buffer plus fd spill slot
    abi::emit_symbol_address(emitter, "rsi", "_tmpfile_template");              // source pointer
    emitter.instruction("mov rax, QWORD PTR [rsi]");                            // load first 8 bytes
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // store first 8 bytes
    emitter.instruction("mov rax, QWORD PTR [rsi + 8]");                        // load next 8 bytes
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // store next 8 bytes
    emitter.instruction("mov rax, QWORD PTR [rsi + 16]");                       // load remainder
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // store remainder
    emitter.instruction("lea rdi, [rbp - 32]");                                 // mkstemp template arg
    emitter.instruction("call mkstemp");                                        // libc mkstemp
    emitter.instruction("cmp eax, 0");                                          // did mkstemp return a negative C int?
    emitter.instruction("jl __rt_tmpfile_fail_x86");                            // mkstemp failed
    emitter.instruction("cdqe");                                                // normalize the C int fd into the runtime's 64-bit descriptor value
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // preserve fd across unlink
    emitter.instruction("lea rdi, [rbp - 32]");                                 // unlink path
    emitter.instruction("call unlink");                                         // libc unlink — file auto-deletes on close
    emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // return fd
    fd_tables::emit_clear_fd_byte(emitter, FdTable::EofFlags, "rax", "r10", "r11");
    fd_tables::emit_clear_fd_byte(emitter, FdTable::PhpWrapperFds, "rax", "r10", "r11");
    fd_tables::emit_clear_fd_byte(emitter, FdTable::StreamOrigin, "rax", "r10", "r11");
    emitter.instruction("mov rdi, rax");                                        // pass the new descriptor to the retire helper
    emitter.instruction("call __rt_ra_retire_fd");                              // a recycled fd number must not serve stale filtered bytes
    emitter.instruction("add rsp, 48");                                         // release frame
    emitter.instruction("pop rbp");                                             // restore caller frame pointer
    emitter.instruction("ret");                                                 // return fd

    emitter.label("__rt_tmpfile_fail_x86");
    emitter.instruction("mov rax, -1");                                         // failure sentinel
    emitter.instruction("add rsp, 48");                                         // release frame (failure path)
    emitter.instruction("pop rbp");                                             // restore caller frame pointer (failure path)
    emitter.instruction("ret");                                                 // return -1
}
