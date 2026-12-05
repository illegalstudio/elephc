//! Purpose:
//! Emits the `__rt_file_get_contents`, `__rt_cstr` runtime helper assembly for file get contents.
//! Keeps PHP filesystem/resource behavior, libc calls, and target-specific ABI variants in one focused emitter.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//!
//! Key details:
//! - I/O helpers bridge PHP strings, resources, descriptors, and libc calls while returning runtime arrays or pointer/length strings.
//! - A `read()` that fails (a directory opens and then answers EISDIR) takes the failure path:
//!   its result is an error, never a byte count to hand back as the string length.

use crate::codegen_support::{emit::Emitter, platform::Arch};
use crate::codegen_support::abi;

pub(super) const FILE_GET_CONTENTS_FAILED_WARNING: &str =
    "Warning: file_get_contents(): Failed to open stream\n";

/// The `php_error_docref` prefix shared with the user-wrapper warning.
const ERROR_ARGS_PREFIX: &str = "Warning: file_get_contents(";
/// The suffix used when `error_include_args` supplied the argument list.
const ERROR_ARGS_SUFFIX: &str = "): Failed to open stream\n";

/// Emits `__rt_file_get_contents`, the runtime helper that reads an entire file into an owned heap buffer.
/// Dispatches to the x86_64 or ARM64 implementation based on `emitter.target`.
/// Input: x1=filename pointer, x2=filename length (PHP string encoding)
/// Output: x1=heap buffer pointer, x2=bytes read (caller owns the buffer)
/// Failure: returns x1=0, x2=0 and emits a "Failed to open stream" warning via `__rt_diag_warning`.
/// Uses stat64 to determine file size, then open+read+close for the actual I/O.
/// Calls `__rt_cstr` to null-terminate the filename before passing to stat/open.
pub fn emit_file_get_contents(emitter: &mut Emitter) {
    if emitter.target.arch == Arch::X86_64 {
        emit_file_get_contents_linux_x86_64(emitter);
        return;
    }

    let plat = emitter.platform;
    let stat_buf = plat.stat_buf_size();
    // Layout: [0..8) path ptr, [8..16) file size, [16..16+stat_buf) stat buffer,
    //         then fd, heap ptr, bytes read, + saved frame regs
    let stat_base = 16;
    let st_size_abs = stat_base + plat.stat_size_offset();
    let locals_start = stat_base + stat_buf;
    let fd_off = locals_start;                // +0: fd
    let heap_off = locals_start + 8;          // +8: heap buffer ptr
    let bread_off = locals_start + 16;        // +16: bytes read
    let frame_size = (locals_start + 24 + 16 + 15) & !15; // +24 locals + 16 saved regs, aligned
    let save_offset = frame_size - 16;

    emitter.blank();
    emitter.comment("--- runtime: file_get_contents ---");
    emitter.label_global("__rt_file_get_contents");

    // -- set up stack frame --
    emitter.instruction(&format!("sub sp, sp, #{}", frame_size));               // allocate stack for stat buf + locals + frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", save_offset));      // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_offset));             // establish new frame pointer

    // -- null-terminate the filename --
    emitter.instruction("bl __rt_cstr");                                        // convert filename to C string, x0=cstr path
    emitter.instruction("str x0, [sp, #0]");                                    // save null-terminated path pointer

    // -- call stat64 to get file size --
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload path for stat64
    emitter.instruction(&format!("add x1, sp, #{}", stat_base));                // pointer to stat buffer on stack
    emitter.syscall(338);
    if plat.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // compare the Linux stat result against the success sentinel
    }
    emitter.instruction(&plat.branch_on_syscall_success("__rt_file_get_contents_stat_ok")); // continue only when stat succeeded
    emitter.instruction("b __rt_file_get_contents_fail");                       // return an empty string and warn when stat fails
    emitter.label("__rt_file_get_contents_stat_ok");

    // -- extract file size from stat struct --
    emitter.instruction(&format!("ldr x9, [sp, #{}]", st_size_abs));            // load st_size from stat struct
    emitter.instruction("str x9, [sp, #8]");                                    // save file size on stack

    // -- open the file for reading --
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload null-terminated path
    emitter.instruction("mov x1, #0");                                          // O_RDONLY = 0
    emitter.instruction("mov x2, #0");                                          // mode not needed for O_RDONLY
    emitter.syscall(5);
    if plat.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // compare the Linux open result against the success sentinel
    }
    emitter.instruction(&plat.branch_on_syscall_success("__rt_file_get_contents_open_ok")); // continue only when open succeeded
    emitter.instruction("b __rt_file_get_contents_fail");                       // return an empty string and warn when open fails
    emitter.label("__rt_file_get_contents_open_ok");
    emitter.instruction(&format!("str x0, [sp, #{}]", fd_off));                 // save fd on stack

    // -- allocate heap buffer for file contents --
    emitter.instruction("ldr x0, [sp, #8]");                                    // load file size as allocation request
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate buffer, x0=pointer
    emitter.instruction("mov x9, #1");                                          // heap kind 1 = persisted elephc string
    emitter.instruction("str x9, [x0, #-8]");                                   // store string kind in the uniform heap header
    emitter.instruction(&format!("str x0, [sp, #{}]", heap_off));               // save heap buffer pointer

    // -- read entire file into buffer --
    emitter.instruction(&format!("ldr x0, [sp, #{}]", fd_off));                 // reload fd
    emitter.instruction(&format!("ldr x1, [sp, #{}]", heap_off));               // buffer pointer for read
    emitter.instruction("ldr x2, [sp, #8]");                                    // file size = bytes to read
    emitter.syscall(3);
    if plat.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // compare the Linux read result against the success sentinel
    }
    emitter.instruction(&plat.branch_on_syscall_success("__rt_file_get_contents_read_ok")); // continue only when read succeeded

    // -- a failed read (a directory, an I/O error) is not a byte count --
    emitter.instruction(&format!("ldr x0, [sp, #{}]", fd_off));                 // reload fd of the unreadable file
    emitter.syscall(6);
    emitter.instruction(&format!("ldr x0, [sp, #{}]", heap_off));               // reload the buffer nothing was read into
    emitter.instruction("bl __rt_heap_free");                                   // release it before reporting the failure
    emitter.instruction("b __rt_file_get_contents_fail");                       // warn and return the failure result
    emitter.label("__rt_file_get_contents_read_ok");
    emitter.instruction(&format!("str x0, [sp, #{}]", bread_off));              // save actual bytes read

    // -- close the file --
    emitter.instruction(&format!("ldr x0, [sp, #{}]", fd_off));                 // reload fd
    emitter.syscall(6);

    // -- return buffer pointer and bytes read --
    emitter.instruction(&format!("ldr x1, [sp, #{}]", heap_off));               // return heap buffer pointer
    emitter.instruction(&format!("ldr x2, [sp, #{}]", bread_off));              // return actual bytes read

    // -- restore frame and return --
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_offset));      // restore frame pointer and return address
    emitter.instruction(&format!("add sp, sp, #{}", frame_size));               // deallocate stack frame
    emitter.instruction("ret");                                                 // return to caller

    emitter.label("__rt_file_get_contents_fail");
    emit_failure_warning_arm64(emitter);
    emitter.instruction("mov x1, #0");                                          // return an empty string pointer on read-path failure
    emitter.instruction("mov x2, #0");                                          // return an empty string length on read-path failure
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_offset));      // restore frame pointer and return address on the failure path
    emitter.instruction(&format!("add sp, sp, #{}", frame_size));               // deallocate stack frame on the failure path
    emitter.instruction("ret");                                                 // return the empty string result for the failed read path
}

/// Emits the `error_include_args`-aware `file_get_contents()` failure warning.
///
/// php-src's `php_verror` puts the evaluated arguments inside the function
/// parentheses when the directive is enabled. The EIR lowering publishes that
/// formatted list in the hidden `$__elephc_error_args` global; a null or non-string
/// value keeps the static `function(): message` shape used before 8.6.
fn emit_failure_warning_arm64(emitter: &mut Emitter) {
    let global = crate::names::ir_global_symbol("__elephc_error_args");
    let static_label = "__rt_fgc_warning_static";
    let done_label = "__rt_fgc_warning_done";
    abi::emit_symbol_address(emitter, "x9", &global);
    emitter.instruction("ldr x0, [x9]");                                        // load the boxed error_include_args value
    emitter.instruction(&format!("cbz x0, {static_label}"));                    // no formatted arguments: keep the static warning
    emitter.instruction("bl __rt_mixed_unbox");                                 // unbox the formatted argument string
    emitter.instruction("cmp x0, #1");                                          // runtime tag 1 = string
    emitter.instruction(&format!("b.ne {static_label}"));                       // a non-string never reaches the warning
    emitter.instruction(&format!("cbz x2, {static_label}"));                    // an empty argument list is the static shape
    emitter.instruction("str x1, [sp, #0]");                                    // reuse the failure-path slot for the argument pointer
    emitter.instruction("str x2, [sp, #8]");                                    // reuse the failure-path slot for the argument length
    abi::emit_symbol_address(emitter, "x1", "_diag_fgc_wrapper_prefix");        // pass "Warning: file_get_contents("
    emitter.instruction(&format!("mov x2, #{}", ERROR_ARGS_PREFIX.len()));      // pass the prefix byte length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // start the diagnostic with the origin
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload the formatted argument pointer
    emitter.instruction("ldr x2, [sp, #8]");                                    // reload the formatted argument length
    emitter.instruction("bl __rt_diag_warning_fragment");                       // append the formatted arguments
    abi::emit_symbol_address(emitter, "x1", "_diag_fgc_args_suffix");           // pass "): Failed to open stream\n"
    emitter.instruction(&format!("mov x2, #{}", ERROR_ARGS_SUFFIX.len()));      // pass the suffix byte length
    emitter.instruction("bl __rt_diag_warning");                                // finish and dispatch the warning
    emitter.instruction(&format!("b {done_label}"));                            // skip the static warning
    emitter.label(static_label);
    abi::emit_symbol_address(emitter, "x1", "_diag_file_get_contents_failed_msg"); // pass the static warning text
    emitter.instruction(&format!("mov x2, #{}", FILE_GET_CONTENTS_FAILED_WARNING.len())); // pass the static warning byte length
    emitter.instruction("bl __rt_diag_warning");                                // emit or suppress the static warning
    emitter.label(done_label);
}

/// x86_64 counterpart of [`emit_failure_warning_arm64`].
fn emit_failure_warning_x86_64(emitter: &mut Emitter) {
    let global = crate::names::ir_global_symbol("__elephc_error_args");
    let static_label = "__rt_fgc_warning_static_x86";
    let done_label = "__rt_fgc_warning_done_x86";
    abi::emit_load_symbol_to_reg(emitter, "rax", &global, 0);
    emitter.instruction("test rax, rax");                                       // is a formatted argument list available?
    emitter.instruction(&format!("jz {static_label}"));                         // no: keep the static warning
    emitter.instruction("mov rdi, rax");                                        // pass the boxed cell to the unbox helper
    emitter.instruction("call __rt_mixed_unbox");                               // unbox the formatted argument string
    emitter.instruction("cmp rax, 1");                                          // runtime tag 1 = string
    emitter.instruction(&format!("jne {static_label}"));                        // a non-string never reaches the warning
    emitter.instruction("test rdx, rdx");                                       // does the string carry bytes?
    emitter.instruction(&format!("jz {static_label}"));                         // an empty argument list is the static shape
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // preserve the argument pointer in the failure-path slot
    emitter.instruction("mov QWORD PTR [rbp - 16], rdx");                       // preserve the argument length in the failure-path slot
    abi::emit_symbol_address(emitter, "rdi", "_diag_fgc_wrapper_prefix");       // pass "Warning: file_get_contents("
    emitter.instruction(&format!("mov esi, {}", ERROR_ARGS_PREFIX.len()));      // pass the prefix byte length
    emitter.instruction("call __rt_diag_warning_fragment");                     // start the diagnostic with the origin
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the formatted argument pointer
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the formatted argument length
    emitter.instruction("call __rt_diag_warning_fragment");                     // append the formatted arguments
    abi::emit_symbol_address(emitter, "rdi", "_diag_fgc_args_suffix");          // pass "): Failed to open stream\n"
    emitter.instruction(&format!("mov esi, {}", ERROR_ARGS_SUFFIX.len()));      // pass the suffix byte length
    emitter.instruction("call __rt_diag_warning");                              // finish and dispatch the warning
    emitter.instruction(&format!("jmp {done_label}"));                          // skip the static warning
    emitter.label(static_label);
    abi::emit_symbol_address(emitter, "rdi", "_diag_file_get_contents_failed_msg"); // pass the static warning text
    emitter.instruction(&format!("mov esi, {}", FILE_GET_CONTENTS_FAILED_WARNING.len())); // pass the static warning byte length
    emitter.instruction("call __rt_diag_warning");                              // emit or suppress the static warning
    emitter.label(done_label);
}

/// Emits the x86_64 Linux implementation of `__rt_file_get_contents`.
/// Uses the System V AMD64 ABI: rdi=path, rsi=stat buffer for stat(); rdi=fd, rsi=buf, rdx=count for read(); returns rax=ptr, rdx=length.
/// Calls `__rt_cstr` to null-terminate the filename.
/// Calls `__rt_heap_alloc` to allocate the owned destination buffer.
/// Calls `__rt_diag_warning` on failure before returning (rax=0, rdx=0).
/// Frame: pushes rbp, allocates `frame_size` bytes on rsp, preserves r10 as a temporary.
fn emit_file_get_contents_linux_x86_64(emitter: &mut Emitter) {
    let stat_buf = emitter.platform.stat_buf_size();
    let size_off = emitter.platform.stat_size_offset();
    let frame_size = ((stat_buf + 48) + 15) & !15;
    let path_off = 8usize;
    let size_slot_off = 16usize;
    let fd_off = 24usize;
    let heap_off = 32usize;
    let bread_off = 40usize;

    emitter.blank();
    emitter.comment("--- runtime: file_get_contents ---");
    emitter.label_global("__rt_file_get_contents");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer while file_get_contents uses stat and I/O spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the temporary path, size, fd, and heap pointer slots
    emitter.instruction(&format!("sub rsp, {}", frame_size));                   // reserve an aligned Linux stat buffer plus local spill slots for the read-path helper

    emitter.instruction("call __rt_cstr");                                      // convert the elephc filename in rax/rdx into a null-terminated C path in rax
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", path_off));   // preserve the C path pointer across the libc stat(), open(), read(), and close() calls

    emitter.instruction("mov rdi, rax");                                        // pass the C path pointer as the first libc stat() argument
    emitter.instruction("lea rsi, [rsp]");                                      // pass the temporary stack stat buffer as the second libc stat() argument
    emitter.instruction("call stat");                                           // populate the temporary Linux stat buffer so the file size can be read safely
    emitter.instruction("cmp eax, 0");                                          // test whether libc stat() succeeded before reading the file metadata
    emitter.instruction("jne __rt_file_get_contents_fail");                     // return the empty string when the input path cannot be stated

    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", size_off));   // load st_size from the temporary Linux stat buffer after libc stat() succeeds
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], r10", size_slot_off)); // preserve the file byte size across the later open(), heap_alloc(), and read() calls

    emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {}]", path_off));   // reload the C path pointer before opening the input file for reading
    emitter.instruction("xor esi, esi");                                        // pass O_RDONLY as the libc open() flags for the file_get_contents() read path
    emitter.instruction("call open");                                           // open the input file for reading through libc open()
    emitter.instruction("cmp eax, 0");                                          // test whether libc open() returned a negative C int descriptor
    emitter.instruction("jl __rt_file_get_contents_fail");                      // return the empty string when the file could not be opened for reading
    emitter.instruction("cdqe");                                                // normalize the successful C int fd into the runtime's 64-bit descriptor value
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", fd_off));     // preserve the opened file descriptor across the later heap allocation and read() call

    emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", size_slot_off)); // reload the requested file size before allocating the owned destination buffer
    emitter.instruction("call __rt_heap_alloc");                                // allocate owned heap storage for the file payload through the shared x86_64 heap wrapper
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(1))); // materialize the owned-string heap kind word with the x86_64 heap marker
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the allocated buffer as a persisted elephc string in the uniform heap header
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", heap_off));   // preserve the owned destination buffer pointer across the libc read() and close() calls

    emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {}]", fd_off));     // pass the opened file descriptor as the first libc read() argument
    emitter.instruction(&format!("mov rsi, QWORD PTR [rbp - {}]", heap_off));   // pass the owned destination buffer as the second libc read() argument
    emitter.instruction(&format!("mov rdx, QWORD PTR [rbp - {}]", size_slot_off)); // pass the requested byte count from the stat-derived file size to libc read()
    emitter.instruction("call read");                                           // read the entire file payload into the owned elephc string buffer through libc read()
    emitter.instruction("cmp rax, 0");                                          // libc read() answers -1 for a directory or an I/O error
    emitter.instruction("jge __rt_file_get_contents_read_ok");                  // a byte count, zero included, is a successful read
    emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {}]", fd_off));     // reload the descriptor of the unreadable file
    emitter.instruction("call close");                                          // close it before reporting the failure
    emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", heap_off));   // reload the buffer nothing was read into
    emitter.instruction("call __rt_heap_free");                                 // release it before reporting the failure
    emitter.instruction("jmp __rt_file_get_contents_fail");                     // warn and return the failure result
    emitter.label("__rt_file_get_contents_read_ok");
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", bread_off));  // preserve the actual read byte count for the final elephc string result pair

    emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {}]", fd_off));     // reload the file descriptor before closing the successfully opened source file
    emitter.instruction("call close");                                          // close the opened source file after the read() call completes

    emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", heap_off));   // return the owned file payload pointer in the x86_64 string result register
    emitter.instruction(&format!("mov rdx, QWORD PTR [rbp - {}]", bread_off));  // return the actual read byte count in the x86_64 string length register
    emitter.instruction(&format!("add rsp, {}", frame_size));                   // release the temporary Linux stat buffer and local spill slots used by file_get_contents()
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning the owned file payload
    emitter.instruction("ret");                                                 // return the owned file contents as an elephc string

    emitter.label("__rt_file_get_contents_fail");
    emit_failure_warning_x86_64(emitter);
    emitter.instruction("xor eax, eax");                                        // return an empty string pointer when the file could not be stated or opened
    emitter.instruction("xor edx, edx");                                        // return an empty string length when the file could not be stated or opened
    emitter.instruction(&format!("add rsp, {}", frame_size));                   // release the temporary Linux stat buffer and local spill slots on the failure path
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning the empty string
    emitter.instruction("ret");                                                 // return the empty string result for the failed read-path helper
}
