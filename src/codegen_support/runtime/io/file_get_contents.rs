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
//! - `st_size` only sizes the first buffer: the helper reads until `read()` answers 0, growing
//!   the buffer when it fills, so procfs/sysfs files that report size 0 and short reads still
//!   return the whole content.
//! - `__rt_file_get_contents_limited` consumes `_file_get_contents_limit`, so a read with a
//!   `$length` stops there: `/dev/zero` never reaches EOF.

use crate::codegen_support::{emit::Emitter, platform::Arch};
use crate::codegen_support::abi;

pub(super) const FILE_GET_CONTENTS_FAILED_WARNING: &str =
    "Warning: file_get_contents(): Failed to open stream\n";

/// Emits `__rt_file_get_contents`, the runtime helper that reads an entire file into an owned heap buffer.
/// Dispatches to the x86_64 or ARM64 implementation based on `emitter.target`.
/// Input: x1=filename pointer, x2=filename length (PHP string encoding)
/// Output: x1=heap buffer pointer, x2=bytes read (caller owns the buffer)
/// Failure: returns x1=0, x2=0 and emits a "Failed to open stream" warning via `__rt_diag_warning`,
/// unless `_stream_open_quiet` is set (`__rt_file_get_contents_quiet`, a wrapper's inner open).
/// Uses stat64 to size the first buffer, then open+read (until EOF, growing the buffer)+close.
/// Calls `__rt_cstr` to null-terminate the filename before passing to stat/open.
/// `__rt_file_get_contents_limited` takes the same registers and stops after the byte count
/// published in `_file_get_contents_limit` (stored plus one, 0 = no limit), which it clears.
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
    let grown_off = locals_start + 24;        // +24: grown heap buffer ptr
    let limit_off = locals_start + 32;        // +32: byte limit plus one
    let frame_size = (locals_start + 40 + 16 + 15) & !15; // +40 locals + 16 saved regs, aligned
    let save_offset = frame_size - 16;

    emitter.blank();
    emitter.comment("--- runtime: file_get_contents ---");
    // -- limited entry: take the published limit and clear it for the next read --
    emitter.label_global("__rt_file_get_contents_limited");
    abi::emit_symbol_address(emitter, "x9", "_file_get_contents_limit");
    emitter.instruction("ldr x3, [x9]");                                        // limit plus one, 0 when the call has none
    emitter.instruction("str xzr, [x9]");                                       // the limit applies to this read only
    emitter.instruction("cmp x3, #0");                                          // was a limit published?
    emitter.instruction("csinv x3, x3, xzr, ne");                               // no limit is the largest unsigned value
    emitter.instruction("b __rt_file_get_contents_bounded");                    // read up to the limit

    // -- unlimited entry --
    emitter.label_global("__rt_file_get_contents");
    emitter.instruction("mov x3, #-1");                                         // no limit is the largest unsigned value
    emitter.instruction("b __rt_file_get_contents_bounded");                    // read until EOF
    emitter.label_global("__rt_file_get_contents_bounded");

    // -- set up stack frame --
    emitter.instruction(&format!("sub sp, sp, #{}", frame_size));               // allocate stack for stat buf + locals + frame
    emitter.instruction(&format!("stp x29, x30, [sp, #{}]", save_offset));      // save frame pointer and return address
    emitter.instruction(&format!("add x29, sp, #{}", save_offset));             // establish new frame pointer
    emitter.instruction(&format!("str x3, [sp, #{}]", limit_off));              // save the limit plus one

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
    emitter.instruction("add x9, x9, #1");                                      // one spare byte lets a regular file reach EOF without growing
    emitter.instruction("mov x10, #4096");                                      // procfs and sysfs files report st_size 0 but have content
    emitter.instruction("cmp x9, #1");                                          // did stat report an empty file?
    emitter.instruction("csel x9, x10, x9, eq");                                // start a zero-size file with a 4096-byte buffer
    emitter.instruction(&format!("ldr x10, [sp, #{}]", limit_off));             // limit plus one
    emitter.instruction("cmp x9, x10");                                         // is the file larger than the limit?
    emitter.instruction("csel x9, x9, x10, ls");                                // never allocate past the limit
    emitter.instruction("str x9, [sp, #8]");                                    // save the buffer capacity on stack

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
    emitter.instruction("ldr x0, [sp, #8]");                                    // load the buffer capacity as allocation request
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate buffer, x0=pointer
    emitter.instruction("mov x9, #1");                                          // heap kind 1 = persisted elephc string
    emitter.instruction("str x9, [x0, #-8]");                                   // store string kind in the uniform heap header
    emitter.instruction(&format!("str x0, [sp, #{}]", heap_off));               // save heap buffer pointer
    emitter.instruction(&format!("str xzr, [sp, #{}]", bread_off));             // nothing has been read yet

    // -- read until EOF into the free tail of the buffer --
    emitter.label("__rt_file_get_contents_read_loop");
    emitter.instruction(&format!("ldr x0, [sp, #{}]", fd_off));                 // reload fd
    emitter.instruction(&format!("ldr x1, [sp, #{}]", heap_off));               // buffer pointer for read
    emitter.instruction(&format!("ldr x9, [sp, #{}]", bread_off));              // bytes already read
    emitter.instruction("add x1, x1, x9");                                      // read after the bytes already in the buffer
    emitter.instruction("ldr x2, [sp, #8]");                                    // buffer capacity
    emitter.instruction("sub x2, x2, x9");                                      // free room left in the buffer
    emitter.instruction(&format!("ldr x10, [sp, #{}]", limit_off));             // limit plus one
    emitter.instruction("sub x10, x10, #1");                                    // byte limit
    emitter.instruction("sub x10, x10, x9");                                    // bytes still allowed
    emitter.instruction("cmp x2, x10");                                         // does the free room exceed them?
    emitter.instruction("csel x2, x2, x10, ls");                                // read no further than the limit
    emitter.instruction("cbz x2, __rt_file_get_contents_read_done");            // the limit is reached: stop before EOF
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
    emitter.instruction("cbz x0, __rt_file_get_contents_read_done");            // read() answers 0 at EOF
    emitter.instruction(&format!("ldr x9, [sp, #{}]", bread_off));              // bytes read before this chunk
    emitter.instruction("add x9, x9, x0");                                      // include this chunk
    emitter.instruction(&format!("str x9, [sp, #{}]", bread_off));              // save the running byte count
    emitter.instruction("ldr x10, [sp, #8]");                                   // buffer capacity
    emitter.instruction("cmp x9, x10");                                         // is the buffer full?
    emitter.instruction("b.lo __rt_file_get_contents_read_loop");               // room left: read the next chunk

    // -- the buffer is full: move the bytes into one twice as large --
    emitter.instruction("lsl x10, x10, #1");                                    // double the capacity
    emitter.instruction("str x10, [sp, #8]");                                   // save the grown capacity
    emitter.instruction("mov x0, x10");                                         // request the grown capacity
    emitter.instruction("bl __rt_heap_alloc");                                  // allocate the grown buffer, x0=pointer
    emitter.instruction("mov x9, #1");                                          // heap kind 1 = persisted elephc string
    emitter.instruction("str x9, [x0, #-8]");                                   // store string kind in the uniform heap header
    emitter.instruction(&format!("str x0, [sp, #{}]", grown_off));              // save the grown buffer across the release call
    emitter.instruction(&format!("ldr x1, [sp, #{}]", heap_off));               // old buffer
    emitter.instruction(&format!("ldr x2, [sp, #{}]", bread_off));              // bytes to move
    emitter.instruction("mov x12, #0");                                         // byte-copy index
    emitter.label("__rt_file_get_contents_grow_copy");
    emitter.instruction("cmp x12, x2");                                         // moved every byte?
    emitter.instruction("b.ge __rt_file_get_contents_grow_done");               // leave the copy loop
    emitter.instruction("ldrb w13, [x1, x12]");                                 // load the next byte from the old buffer
    emitter.instruction("strb w13, [x0, x12]");                                 // store it in the grown buffer
    emitter.instruction("add x12, x12, #1");                                    // advance the copy index
    emitter.instruction("b __rt_file_get_contents_grow_copy");                  // move the next byte
    emitter.label("__rt_file_get_contents_grow_done");
    emitter.instruction("mov x0, x1");                                          // old buffer
    emitter.instruction("bl __rt_heap_free");                                   // release the old buffer
    emitter.instruction(&format!("ldr x0, [sp, #{}]", grown_off));              // grown buffer
    emitter.instruction(&format!("str x0, [sp, #{}]", heap_off));               // it now holds the content
    emitter.instruction("b __rt_file_get_contents_read_loop");                  // read the next chunk
    emitter.label("__rt_file_get_contents_read_done");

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
    abi::emit_symbol_address(emitter, "x9", "_stream_open_quiet");
    emitter.instruction("ldr x9, [x9]");                                        // opened as the inner stream of a wrapper?
    emitter.instruction("cbnz x9, __rt_file_get_contents_fail_quiet");          // php opens it without reporting errors
    abi::emit_symbol_address(emitter, "x1", "_diag_file_get_contents_failed_msg");
    emitter.instruction(&format!("mov x2, #{}", FILE_GET_CONTENTS_FAILED_WARNING.len())); // pass the warning byte length to the diagnostic helper
    emitter.instruction("bl __rt_diag_warning");                                // emit or suppress the file_get_contents() failure warning
    emitter.label("__rt_file_get_contents_fail_quiet");
    emitter.instruction("mov x1, #0");                                          // return an empty string pointer on read-path failure
    emitter.instruction("mov x2, #0");                                          // return an empty string length on read-path failure
    emitter.instruction(&format!("ldp x29, x30, [sp, #{}]", save_offset));      // restore frame pointer and return address on the failure path
    emitter.instruction(&format!("add sp, sp, #{}", frame_size));               // deallocate stack frame on the failure path
    emitter.instruction("ret");                                                 // return the empty string result for the failed read path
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
    // glibc's x86_64 `struct stat` is 144 bytes, 16 more than `stat_buf_size()`, and `stat()`
    // clears that tail, so the slots must stay above it.
    let frame_size = ((stat_buf + 16 + 64) + 15) & !15;
    let path_off = 8usize;
    let size_slot_off = 16usize;
    let fd_off = 24usize;
    let heap_off = 32usize;
    let bread_off = 40usize;
    let grown_off = 48usize;
    let limit_off = 56usize;

    emitter.blank();
    emitter.comment("--- runtime: file_get_contents ---");
    // -- limited entry: take the published limit and clear it for the next read --
    emitter.label_global("__rt_file_get_contents_limited");
    abi::emit_load_symbol_to_reg(emitter, "rcx", "_file_get_contents_limit", 0);
    emitter.instruction("xor r10d, r10d");                                      // the limit applies to this read only
    abi::emit_store_reg_to_symbol(emitter, "r10", "_file_get_contents_limit", 0);
    emitter.instruction("mov r10, -1");                                         // no limit is the largest unsigned value
    emitter.instruction("test rcx, rcx");                                       // was a limit published?
    emitter.instruction("cmovz rcx, r10");                                      // read until EOF without one
    emitter.instruction("jmp __rt_file_get_contents_bounded");                  // read up to the limit

    // -- unlimited entry --
    emitter.label_global("__rt_file_get_contents");
    emitter.instruction("mov rcx, -1");                                         // no limit is the largest unsigned value
    emitter.instruction("jmp __rt_file_get_contents_bounded");                  // read until EOF
    emitter.label_global("__rt_file_get_contents_bounded");

    emitter.instruction("push rbp");                                            // preserve the caller frame pointer while file_get_contents uses stat and I/O spill slots
    emitter.instruction("mov rbp, rsp");                                        // establish a stable frame base for the temporary path, size, fd, and heap pointer slots
    emitter.instruction(&format!("sub rsp, {}", frame_size));                   // reserve an aligned Linux stat buffer plus local spill slots for the read-path helper

    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rcx", limit_off));  // save the limit plus one

    emitter.instruction("call __rt_cstr");                                      // convert the elephc filename in rax/rdx into a null-terminated C path in rax
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", path_off));   // preserve the C path pointer across the libc stat(), open(), read(), and close() calls

    emitter.instruction("mov rdi, rax");                                        // pass the C path pointer as the first libc stat() argument
    emitter.instruction("lea rsi, [rsp]");                                      // pass the temporary stack stat buffer as the second libc stat() argument
    emitter.instruction("call stat");                                           // populate the temporary Linux stat buffer so the file size can be read safely
    emitter.instruction("cmp eax, 0");                                          // test whether libc stat() succeeded before reading the file metadata
    emitter.instruction("jne __rt_file_get_contents_fail");                     // return the empty string when the input path cannot be stated

    emitter.instruction(&format!("mov r10, QWORD PTR [rsp + {}]", size_off));   // load st_size from the temporary Linux stat buffer after libc stat() succeeds
    emitter.instruction("add r10, 1");                                          // one spare byte lets a regular file reach EOF without growing
    emitter.instruction("mov r11, 4096");                                       // procfs and sysfs files report st_size 0 but have content
    emitter.instruction("cmp r10, 1");                                          // did stat report an empty file?
    emitter.instruction("cmove r10, r11");                                      // start a zero-size file with a 4096-byte buffer
    emitter.instruction(&format!("mov r11, QWORD PTR [rbp - {}]", limit_off));  // limit plus one
    emitter.instruction("cmp r10, r11");                                        // is the file larger than the limit?
    emitter.instruction("cmova r10, r11");                                      // never allocate past the limit
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], r10", size_slot_off)); // preserve the buffer capacity across the later open(), heap_alloc(), and read() calls

    emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {}]", path_off));   // reload the C path pointer before opening the input file for reading
    emitter.instruction("xor esi, esi");                                        // pass O_RDONLY as the libc open() flags for the file_get_contents() read path
    emitter.instruction("call open");                                           // open the input file for reading through libc open()
    emitter.instruction("cmp eax, 0");                                          // test whether libc open() returned a negative C int descriptor
    emitter.instruction("jl __rt_file_get_contents_fail");                      // return the empty string when the file could not be opened for reading
    emitter.instruction("cdqe");                                                // normalize the successful C int fd into the runtime's 64-bit descriptor value
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", fd_off));     // preserve the opened file descriptor across the later heap allocation and read() call

    emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", size_slot_off)); // reload the buffer capacity before allocating the owned destination buffer
    emitter.instruction("call __rt_heap_alloc");                                // allocate owned heap storage for the file payload through the shared x86_64 heap wrapper
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(1))); // materialize the owned-string heap kind word with the x86_64 heap marker
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the allocated buffer as a persisted elephc string in the uniform heap header
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", heap_off));   // preserve the owned destination buffer pointer across the libc read() and close() calls
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], 0", bread_off));    // nothing has been read yet

    emitter.label("__rt_file_get_contents_read_loop");
    emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {}]", fd_off));     // pass the opened file descriptor as the first libc read() argument
    emitter.instruction(&format!("mov rsi, QWORD PTR [rbp - {}]", heap_off));   // load the owned destination buffer
    emitter.instruction(&format!("mov r10, QWORD PTR [rbp - {}]", bread_off));  // load the bytes already read
    emitter.instruction("add rsi, r10");                                        // read after the bytes already in the buffer
    emitter.instruction(&format!("mov rdx, QWORD PTR [rbp - {}]", size_slot_off)); // load the buffer capacity
    emitter.instruction("sub rdx, r10");                                        // pass the free room left in the buffer as the libc read() count
    emitter.instruction(&format!("mov r11, QWORD PTR [rbp - {}]", limit_off));  // limit plus one
    emitter.instruction("sub r11, 1");                                          // byte limit
    emitter.instruction("sub r11, r10");                                        // bytes still allowed
    emitter.instruction("cmp rdx, r11");                                        // does the free room exceed them?
    emitter.instruction("cmova rdx, r11");                                      // read no further than the limit
    emitter.instruction("test rdx, rdx");                                       // is anything left to read?
    emitter.instruction("jz __rt_file_get_contents_read_done");                 // the limit is reached: stop before EOF
    emitter.instruction("call read");                                           // read the next chunk of the file payload through libc read()
    emitter.instruction("cmp rax, 0");                                          // libc read() answers -1 for a directory or an I/O error
    emitter.instruction("jge __rt_file_get_contents_read_ok");                  // a byte count, zero included, is a successful read
    emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {}]", fd_off));     // reload the descriptor of the unreadable file
    emitter.instruction("call close");                                          // close it before reporting the failure
    emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", heap_off));   // reload the buffer nothing was read into
    emitter.instruction("call __rt_heap_free");                                 // release it before reporting the failure
    emitter.instruction("jmp __rt_file_get_contents_fail");                     // warn and return the failure result
    emitter.label("__rt_file_get_contents_read_ok");
    emitter.instruction("test rax, rax");                                       // read() answers 0 at EOF
    emitter.instruction("jz __rt_file_get_contents_read_done");                 // stop reading at EOF
    emitter.instruction(&format!("add rax, QWORD PTR [rbp - {}]", bread_off));  // include this chunk in the running byte count
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", bread_off));  // save the running byte count
    emitter.instruction(&format!("cmp rax, QWORD PTR [rbp - {}]", size_slot_off)); // is the buffer full?
    emitter.instruction("jb __rt_file_get_contents_read_loop");                 // room left: read the next chunk

    emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", size_slot_off)); // the buffer is full: load its capacity
    emitter.instruction("shl rax, 1");                                          // double the capacity
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", size_slot_off)); // save the grown capacity
    emitter.instruction("call __rt_heap_alloc");                                // allocate the grown buffer
    emitter.instruction(&format!("mov r10, 0x{:x}", crate::codegen_support::sentinels::x86_64_heap_kind_word(1))); // materialize the owned-string heap kind word with the x86_64 heap marker
    emitter.instruction("mov QWORD PTR [rax - 8], r10");                        // stamp the grown buffer as a persisted elephc string
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", grown_off));  // save the grown buffer across the release call
    emitter.instruction(&format!("mov rsi, QWORD PTR [rbp - {}]", heap_off));   // old buffer
    emitter.instruction(&format!("mov rcx, QWORD PTR [rbp - {}]", bread_off));  // bytes to move
    emitter.instruction("xor r10, r10");                                        // byte-copy index
    emitter.label("__rt_file_get_contents_grow_copy");
    emitter.instruction("cmp r10, rcx");                                        // moved every byte?
    emitter.instruction("jae __rt_file_get_contents_grow_done");                // leave the copy loop
    emitter.instruction("mov r11b, BYTE PTR [rsi + r10]");                      // load the next byte from the old buffer
    emitter.instruction("mov BYTE PTR [rax + r10], r11b");                      // store it in the grown buffer
    emitter.instruction("add r10, 1");                                          // advance the copy index
    emitter.instruction("jmp __rt_file_get_contents_grow_copy");                // move the next byte
    emitter.label("__rt_file_get_contents_grow_done");
    emitter.instruction("mov rax, rsi");                                        // old buffer
    emitter.instruction("call __rt_heap_free");                                 // release the old buffer
    emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", grown_off));  // grown buffer
    emitter.instruction(&format!("mov QWORD PTR [rbp - {}], rax", heap_off));   // it now holds the content
    emitter.instruction("jmp __rt_file_get_contents_read_loop");                // read the next chunk
    emitter.label("__rt_file_get_contents_read_done");

    emitter.instruction(&format!("mov rdi, QWORD PTR [rbp - {}]", fd_off));     // reload the file descriptor before closing the successfully opened source file
    emitter.instruction("call close");                                          // close the opened source file after the read() call completes

    emitter.instruction(&format!("mov rax, QWORD PTR [rbp - {}]", heap_off));   // return the owned file payload pointer in the x86_64 string result register
    emitter.instruction(&format!("mov rdx, QWORD PTR [rbp - {}]", bread_off));  // return the actual read byte count in the x86_64 string length register
    emitter.instruction(&format!("add rsp, {}", frame_size));                   // release the temporary Linux stat buffer and local spill slots used by file_get_contents()
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning the owned file payload
    emitter.instruction("ret");                                                 // return the owned file contents as an elephc string

    emitter.label("__rt_file_get_contents_fail");
    abi::emit_load_symbol_to_reg(emitter, "r10", "_stream_open_quiet", 0);
    emitter.instruction("test r10, r10");                                       // opened as the inner stream of a wrapper?
    emitter.instruction("jnz __rt_file_get_contents_fail_quiet");               // php opens it without reporting errors
    abi::emit_symbol_address(emitter, "rdi", "_diag_file_get_contents_failed_msg"); // pass the file_get_contents() warning text pointer to the diagnostic helper
    emitter.instruction(&format!("mov esi, {}", FILE_GET_CONTENTS_FAILED_WARNING.len())); // pass the warning byte length to the diagnostic helper
    emitter.instruction("call __rt_diag_warning");                              // emit or suppress the file_get_contents() failure warning
    emitter.label("__rt_file_get_contents_fail_quiet");
    emitter.instruction("xor eax, eax");                                        // return an empty string pointer when the file could not be stated or opened
    emitter.instruction("xor edx, edx");                                        // return an empty string length when the file could not be stated or opened
    emitter.instruction(&format!("add rsp, {}", frame_size));                   // release the temporary Linux stat buffer and local spill slots on the failure path
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer before returning the empty string
    emitter.instruction("ret");                                                 // return the empty string result for the failed read-path helper
}
