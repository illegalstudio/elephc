//! Purpose:
//! Emits the per-descriptor filtered read-ahead helpers (`__rt_ra_*`). A stream with a read
//! filter is read the way PHP reads it: the raw descriptor is drained in 8 KiB chunks, each
//! chunk runs through the attached filter once, and every reader (`fread`, `fgetc`, `fgets`,
//! `fgetcsv`, `fscanf`, `stream_get_line`, `fpassthru`, `stream_copy_to_stream`, ...) consumes
//! the same filtered bytes, so mixed line and block reads stay consistent.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - `__rt_fread` (dispatch), `__rt_fgets`, `__rt_stream_get_line`, `__rt_fpassthru`,
//!   `__rt_stream_copy_to_stream`, `__rt_pclose`, and the EIR fclose/fseek/rewind/ftell and
//!   `stream_get_contents` offset lowerers.
//!
//! Key details:
//! - `FdTable::ReadAhead` holds one pointer per fd to a libc `realloc` block laid out as
//!   `[0] read offset`, `[8] end offset`, `[16] data capacity`, `[24..] filtered bytes`.
//!   The block is process metadata outside the PHP heap (like the fd tables themselves), so
//!   heap-debug accounting never sees it; `fclose`/`pclose` free it and clear the entry.
//! - Every other way a descriptor number can be recycled is covered too: implicit closes
//!   (a stream resource freed without `fclose`) and successful opens (`fopen`, `tmpfile`,
//!   `popen`, socket connect/accept) call `__rt_ra_retire_fd`, which drops the buffer and the
//!   per-fd filter/EOF/chunk scalars, and the web request reset frees every block through
//!   `__rt_ra_release_all`, so a reused fd can never serve a previous stream's bytes.
//! - A descriptor is "active" when it has a read filter attached or still holds unread
//!   filtered bytes (a filter removed mid-stream keeps its already-filtered bytes, as in PHP).
//!   Unfiltered descriptors with an empty buffer keep the original direct read paths.
//! - Refills only happen once the buffer is empty, so the EOF flag `__rt_fread_direct` sets on
//!   a zero-byte raw read can never hide unread buffered bytes from `feof()`.
//! - `__rt_ra_fread` is greedy (keeps refilling until the request is met or EOF) only for
//!   seekable descriptors, mirroring PHP's plain-file/memory/temp read loop; pipes, sockets and
//!   the `php://` descriptor streams tagged in `_php_wrapper_fds` (STDIN, `php://fd/N`, ...)
//!   return what one refill produced instead of blocking for more. A refill itself makes one
//!   raw read: `__rt_fread_direct` skips its greedy plain-file tail for filtered descriptors.

use crate::codegen_support::abi;
use crate::codegen_support::fd_tables::{self, FdTable, DESC_CAP, DESC_PTR};
use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Raw bytes requested from the descriptor per refill (PHP's default stream chunk size).
const FILL_CHUNK: usize = 8192;
/// Byte offset of the read cursor inside a read-ahead block.
const RA_RD: usize = 0;
/// Byte offset of the end-of-data cursor inside a read-ahead block.
const RA_WR: usize = 8;
/// Byte offset of the data capacity inside a read-ahead block.
const RA_CAP: usize = 16;
/// Byte offset of the first buffered byte inside a read-ahead block.
const RA_DATA: usize = 24;

/// Emits every read-ahead helper for the current target.
pub fn emit_read_ahead(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_active_aarch64(emitter);
            emit_take_aarch64(emitter);
            emit_fill_aarch64(emitter);
            emit_read_into_aarch64(emitter);
            emit_fread_aarch64(emitter);
            emit_seek_prepare_aarch64(emitter);
            emit_tell_adjust_aarch64(emitter);
            emit_release_aarch64(emitter);
            emit_retire_fd_aarch64(emitter);
            emit_release_all_aarch64(emitter);
        }
        Arch::X86_64 => {
            emit_active_x86_64(emitter);
            emit_take_x86_64(emitter);
            emit_fill_x86_64(emitter);
            emit_read_into_x86_64(emitter);
            emit_fread_x86_64(emitter);
            emit_seek_prepare_x86_64(emitter);
            emit_tell_adjust_x86_64(emitter);
            emit_release_x86_64(emitter);
            emit_retire_fd_x86_64(emitter);
            emit_release_all_x86_64(emitter);
        }
    }
}

/// Emits the inline "is this fd filtered or holding buffered bytes?" test.
///
/// Branches to `active_label` when the fd in `fd` has a read filter attached or a non-empty
/// read-ahead buffer, and falls through otherwise. Clobbers `r1`..`r3` (distinct from `fd`)
/// and the flags; every other register is preserved, so it fits a helper's entry sequence.
pub(crate) fn emit_active_test(emitter: &mut Emitter, fd: &str, regs: [&str; 3], active_label: &str) {
    let [r1, r2, r3] = regs;
    let idle_label = format!("{active_label}_idle");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadFilters, fd, r1, r2);
    match emitter.target.arch {
        Arch::AArch64 => {
            let w2 = format!("w{}", &r2[1..]);
            emitter.instruction(&format!("ldrb {w2}, [{r1}]"));                 // read filter id attached to this fd (0 = none)
            emitter.instruction(&format!("cbnz {w2}, {active_label}"));         // a filtered fd always reads through the read-ahead buffer
            fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, fd, r1, r2);
            emitter.instruction(&format!("ldr {r1}, [{r1}]"));                  // read-ahead block of this fd (0 = never buffered)
            emitter.instruction(&format!("cbz {r1}, {idle_label}"));            // no block: nothing buffered
            emitter.instruction(&format!("ldp {r2}, {r3}, [{r1}, #{RA_RD}]"));  // load the read and end cursors
            emitter.instruction(&format!("cmp {r2}, {r3}"));                    // are filtered bytes still waiting?
            emitter.instruction(&format!("b.lo {active_label}"));               // unread filtered bytes must be served first
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("cmp BYTE PTR [{r1}], 0"));            // is a read filter attached to this fd?
            emitter.instruction(&format!("jne {active_label}"));                // a filtered fd always reads through the read-ahead buffer
            fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, fd, r1, r2);
            emitter.instruction(&format!("mov {r1}, QWORD PTR [{r1}]"));        // read-ahead block of this fd (0 = never buffered)
            emitter.instruction(&format!("test {r1}, {r1}"));                   // was this fd ever buffered?
            emitter.instruction(&format!("jz {idle_label}"));                   // no block: nothing buffered
            emitter.instruction(&format!("mov {r3}, QWORD PTR [{r1} + {RA_RD}]")); // load the read cursor
            emitter.instruction(&format!("cmp {r3}, QWORD PTR [{r1} + {RA_WR}]")); // are filtered bytes still waiting?
            emitter.instruction(&format!("jb {active_label}"));                 // unread filtered bytes must be served first
        }
    }
    emitter.label(&idle_label);
}

// ---------------------------------------------------------------------------------------------
// AArch64
// ---------------------------------------------------------------------------------------------

/// `__rt_ra_active(x0 = fd) -> x0 = 1 when reads must go through the read-ahead buffer, else 0`.
/// Leaf; clobbers x9..x11.
fn emit_active_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_active ---");
    emitter.label_global("__rt_ra_active");
    emit_active_test(emitter, "x0", ["x9", "x10", "x11"], "__rt_ra_active_yes");
    emitter.instruction("mov x0, #0");                                          // unfiltered and nothing buffered: callers keep their raw path
    emitter.instruction("ret");                                                 // return the idle verdict
    emitter.label("__rt_ra_active_yes");
    emitter.instruction("mov x0, #1");                                          // filtered or buffered: callers must read through the buffer
    emitter.instruction("ret");                                                 // return the active verdict
}

/// `__rt_ra_take(x0 = fd, x1 = dst, x2 = len) -> x0 = bytes copied out of the buffer`.
/// Leaf; never refills. Clobbers x9..x14.
fn emit_take_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_take ---");
    emitter.label_global("__rt_ra_take");
    emitter.instruction("cmp x2, #1");                                          // does the caller want at least one byte?
    emitter.instruction("b.lt __rt_ra_take_none");                              // non-positive requests copy nothing
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x9, [x9]");                                        // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("cbz x9, __rt_ra_take_none");                           // no block: nothing to copy
    emitter.instruction(&format!("ldp x10, x11, [x9, #{RA_RD}]"));              // load the read and end cursors
    emitter.instruction("sub x12, x11, x10");                                   // filtered bytes still waiting
    emitter.instruction("cmp x12, x2");                                         // more waiting than requested?
    emitter.instruction("csel x12, x12, x2, lo");                               // copy min(waiting, requested) bytes
    emitter.instruction("cbz x12, __rt_ra_take_none");                          // the buffer is drained
    emitter.instruction(&format!("add x13, x9, #{RA_DATA}"));                   // first data byte of the block
    emitter.instruction("add x13, x13, x10");                                   // first unread filtered byte
    emitter.instruction("mov x14, #0");                                         // copy index
    emitter.label("__rt_ra_take_copy");
    emitter.instruction("ldrb w11, [x13, x14]");                                // load one buffered byte
    emitter.instruction("strb w11, [x1, x14]");                                 // store it at the caller's destination
    emitter.instruction("add x14, x14, #1");                                    // advance the copy index
    emitter.instruction("cmp x14, x12");                                        // copied every byte?
    emitter.instruction("b.lo __rt_ra_take_copy");                              // keep copying
    emitter.instruction("add x10, x10, x12");                                   // advance the read cursor past the copied bytes
    emitter.instruction(&format!("str x10, [x9, #{RA_RD}]"));                   // publish the new read cursor
    emitter.instruction("mov x0, x12");                                         // return the byte count copied
    emitter.instruction("ret");                                                 // return to the caller
    emitter.label("__rt_ra_take_none");
    emitter.instruction("mov x0, #0");                                          // nothing copied
    emitter.instruction("ret");                                                 // return to the caller
}

/// `__rt_ra_fill(x0 = fd) -> x0 = filtered bytes now buffered (0 at EOF, on a would-block miss,
/// or when the filter swallowed the whole chunk)`. Only called with an empty buffer.
fn emit_fill_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_fill ---");
    emitter.label_global("__rt_ra_fill");
    // Frame: [0] fd, [8] chunk pointer, [16] chunk length, [24] block, [32] x29/x30.
    emitter.instruction("sub sp, sp, #48");                                     // frame for the fd, the filtered chunk, and the block
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the fd across the raw read
    emitter.instruction(&format!("mov x1, #{FILL_CHUNK}"));                     // read one PHP-sized chunk from the raw descriptor
    emitter.instruction("bl __rt_fread_direct");                                // raw read + attached filter; x1/x2 = filtered chunk
    emitter.instruction("str x1, [sp, #8]");                                    // save the filtered chunk pointer
    emitter.instruction("str x2, [sp, #16]");                                   // save the filtered chunk length
    emitter.instruction("cbz x2, __rt_ra_fill_ret");                            // EOF, would-block, or swallowed chunk: nothing to buffer
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd for the block lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x0, [x9]");                                        // current block of this fd (0 = none yet)
    emitter.instruction("cbz x0, __rt_ra_fill_grow");                           // first buffered chunk: allocate the block
    emitter.instruction(&format!("ldr x10, [x0, #{RA_CAP}]"));                  // current data capacity
    emitter.instruction("cmp x10, x2");                                         // does the chunk fit?
    emitter.instruction("b.hs __rt_ra_fill_have");                              // reuse the block as is
    emitter.label("__rt_ra_fill_grow");
    emitter.instruction(&format!("add x1, x2, #{RA_DATA}"));                    // block size = header + chunk length
    emitter.bl_c("realloc");
    emitter.instruction("cbz x0, __rt_ra_fill_failed");                         // libc refused: out-of-memory fatal
    emitter.instruction("ldr x10, [sp, #16]");                                  // reload the chunk length
    emitter.instruction(&format!("str x10, [x0, #{RA_CAP}]"));                  // record the new data capacity
    emitter.instruction("str x0, [sp, #24]");                                   // keep the block across the table write
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload the fd for the table write
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadAhead, "x1", "x9");
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the block
    emitter.instruction("str x0, [x9]");                                        // publish the block for this fd
    emitter.label("__rt_ra_fill_have");
    emitter.instruction(&format!("str xzr, [x0, #{RA_RD}]"));                   // the read cursor restarts at the chunk start
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the chunk length
    emitter.instruction(&format!("str x2, [x0, #{RA_WR}]"));                    // the end cursor marks the chunk end
    emitter.instruction(&format!("add x0, x0, #{RA_DATA}"));                    // memcpy dest = block data
    emitter.instruction("ldr x1, [sp, #8]");                                    // memcpy src = filtered chunk
    emitter.bl_c("memcpy");
    emitter.instruction("ldr x1, [sp, #8]");                                    // filtered chunk pointer
    emitter.instruction("mov x2, #0");                                          // release the whole chunk window
    emitter.instruction("bl __rt_concat_publish");                              // hand the chunk's scratch window back
    emitter.instruction("ldr x0, [sp, #8]");                                    // filtered chunk pointer
    emitter.instruction("bl __rt_decref_any");                                  // release a heap-backed or user-filter chunk
    emitter.label("__rt_ra_fill_ret");
    emitter.instruction("ldr x0, [sp, #16]");                                   // return the buffered byte count
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return to the caller
    emitter.label("__rt_ra_fill_failed");
    emitter.instruction("ldr x0, [sp, #16]");                                   // chunk length that could not be buffered
    emitter.instruction(&format!("add x0, x0, #{RA_DATA}"));                    // x0 = the byte size realloc refused
    emitter.instruction("b __rt_heap_allocation_failed");                       // unconditional cross-atom branch to the out-of-memory fatal
}

/// `__rt_ra_read_into(x0 = fd, x1 = dst, x2 = len) -> x0 = bytes produced (0 at EOF)`.
/// Serves buffered bytes first and refills at most once, like one raw `read()`.
fn emit_read_into_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_read_into ---");
    emitter.label_global("__rt_ra_read_into");
    emitter.instruction("sub sp, sp, #48");                                     // frame for the fd, destination, and length
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the fd
    emitter.instruction("str x1, [sp, #8]");                                    // save the destination
    emitter.instruction("str x2, [sp, #16]");                                   // save the requested length
    emitter.instruction("bl __rt_ra_take");                                     // serve already-filtered bytes first
    emitter.instruction("cbnz x0, __rt_ra_read_into_ret");                      // some bytes were waiting
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd
    emitter.instruction("bl __rt_ra_fill");                                     // refill the empty buffer through the filter
    emitter.instruction("cbz x0, __rt_ra_read_into_ret");                       // nothing produced: report 0 bytes
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd
    emitter.instruction("ldr x1, [sp, #8]");                                    // reload the destination
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the requested length
    emitter.instruction("bl __rt_ra_take");                                     // serve the freshly filtered bytes
    emitter.label("__rt_ra_read_into_ret");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return the byte count in x0
}

/// `__rt_ra_fread(x0 = fd, x1 = len) -> x1/x2 = filtered string`, the `__rt_fread` body for
/// active descriptors.
fn emit_fread_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_fread ---");
    emitter.label_global("__rt_ra_fread");
    emitter.instruction("cmp x1, #1");                                          // does the caller request at least one byte?
    emitter.instruction("b.ge __rt_ra_fread_sized");                            // positive requests read through the buffer
    emitter.instruction("b __rt_fread_direct");                                 // keep the direct path's non-positive-length behavior
    emitter.label("__rt_ra_fread_sized");
    // Frame: [0] fd, [8] requested length, [16] destination, [24] bytes gathered, [32] x29/x30.
    emitter.instruction("sub sp, sp, #48");                                     // frame for the read state
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the fd
    emitter.instruction("str x1, [sp, #8]");                                    // save the requested length
    emitter.instruction("str xzr, [sp, #24]");                                  // nothing gathered yet
    emitter.instruction("mov x0, x1");                                          // reserve room for the whole request
    emitter.instruction("bl __rt_concat_reserve");                              // concat scratch or owned heap storage
    emitter.instruction("str x0, [sp, #16]");                                   // save the destination
    emitter.instruction("mov x1, x0");                                          // claim the whole window ...
    emitter.instruction("ldr x2, [sp, #8]");                                    // ... for the requested length ...
    emitter.instruction("bl __rt_concat_publish");                              // ... so refill chunks land after it
    emitter.label("__rt_ra_fread_loop");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd
    emitter.instruction("ldr x9, [sp, #24]");                                   // bytes gathered so far
    emitter.instruction("ldr x1, [sp, #16]");                                   // destination start
    emitter.instruction("add x1, x1, x9");                                      // append after the gathered bytes
    emitter.instruction("ldr x2, [sp, #8]");                                    // requested length
    emitter.instruction("sub x2, x2, x9");                                      // bytes still missing
    emitter.instruction("bl __rt_ra_take");                                     // copy buffered filtered bytes
    emitter.instruction("ldr x9, [sp, #24]");                                   // bytes gathered before this copy
    emitter.instruction("add x9, x9, x0");                                      // add the copied bytes
    emitter.instruction("str x9, [sp, #24]");                                   // save the new total
    emitter.instruction("ldr x10, [sp, #8]");                                   // requested length
    emitter.instruction("cmp x9, x10");                                         // request satisfied?
    emitter.instruction("b.hs __rt_ra_fread_done");                             // yes: return the bytes
    emitter.instruction("cbz x9, __rt_ra_fread_fill");                          // nothing yet: always refill once
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd for the php:// wrapper lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::PhpWrapperFds, "x0", "x9", "x10");
    emitter.instruction("ldrb w9, [x9]");                                       // _php_wrapper_fds[fd] (0 past the table)
    emitter.instruction("cbnz w9, __rt_ra_fread_done");                         // STDIN, php://fd/N, ...: never greedy, even on a file
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd for the seekability probe
    emitter.instruction("mov x1, #0");                                          // offset 0 ...
    emitter.instruction("mov x2, #1");                                          // ... from SEEK_CUR: a harmless position query
    emitter.syscall(199);
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative lseek result means not seekable
    }
    emitter.instruction(&emitter.platform.branch_on_syscall_success("__rt_ra_fread_fill")); // seekable (plain file): keep reading greedily like PHP
    emitter.instruction("b __rt_ra_fread_done");                                // pipes and sockets return what is already gathered
    emitter.label("__rt_ra_fread_fill");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd
    emitter.instruction("bl __rt_ra_fill");                                     // refill the empty buffer through the filter
    emitter.instruction("cbnz x0, __rt_ra_fread_loop");                         // copy the fresh bytes
    emitter.label("__rt_ra_fread_done");
    emitter.instruction("ldr x1, [sp, #16]");                                   // result pointer
    emitter.instruction("ldr x2, [sp, #24]");                                   // result length
    emitter.instruction("bl __rt_concat_publish");                              // shrink the claimed window to the bytes returned
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return the filtered string in x1/x2
}

/// `__rt_ra_seek_prepare(x0 = fd, x1 = offset, x2 = whence) -> x1 = offset for lseek`.
/// Drops the buffered bytes before a seek; a `SEEK_CUR` offset is rebased from the logical
/// position the caller sees to the raw descriptor position. Leaf; preserves x0 and x2.
fn emit_seek_prepare_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_seek_prepare ---");
    emitter.label_global("__rt_ra_seek_prepare");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x9, [x9]");                                        // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("cbz x9, __rt_ra_seek_prepare_ret");                    // nothing buffered: seek as requested
    emitter.instruction("cmp x2, #1");                                          // SEEK_CUR?
    emitter.instruction("b.ne __rt_ra_seek_prepare_drop");                      // absolute seeks need no rebasing
    emitter.instruction(&format!("ldp x10, x11, [x9, #{RA_RD}]"));              // load the read and end cursors
    emitter.instruction("sub x11, x11, x10");                                   // unread filtered bytes the raw fd is ahead by
    emitter.instruction("sub x1, x1, x11");                                     // rebase the relative offset onto the raw position
    emitter.label("__rt_ra_seek_prepare_drop");
    emitter.instruction(&format!("str xzr, [x9, #{RA_RD}]"));                   // drop the buffered bytes ...
    emitter.instruction(&format!("str xzr, [x9, #{RA_WR}]"));                   // ... the seek invalidates them
    emitter.label("__rt_ra_seek_prepare_ret");
    emitter.instruction("ret");                                                 // return with x0/x2 untouched and x1 rebased
}

/// `__rt_ra_tell_adjust(x0 = fd, x1 = raw position) -> x0 = logical position`. Leaf.
fn emit_tell_adjust_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_tell_adjust ---");
    emitter.label_global("__rt_ra_tell_adjust");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("mov x0, x1");                                          // default: the raw position is the logical one
    emitter.instruction("ldr x9, [x9]");                                        // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("cbz x9, __rt_ra_tell_adjust_ret");                     // nothing buffered
    emitter.instruction(&format!("ldp x10, x11, [x9, #{RA_RD}]"));              // load the read and end cursors
    emitter.instruction("sub x11, x11, x10");                                   // unread filtered bytes the raw fd is ahead by
    emitter.instruction("sub x0, x0, x11");                                     // report the position of the next unread byte
    emitter.label("__rt_ra_tell_adjust_ret");
    emitter.instruction("ret");                                                 // return the logical position in x0
}

/// `__rt_ra_release(x0 = fd) -> x0 = fd`: frees the block and clears the entry so a reused
/// descriptor number never inherits stale filtered bytes.
fn emit_release_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_release ---");
    emitter.label_global("__rt_ra_release");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x10, [x9]");                                       // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("cbz x10, __rt_ra_release_none");                       // nothing to free
    emitter.instruction("sub sp, sp, #32");                                     // frame for the libc call
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // keep the fd for the caller
    emitter.instruction("str xzr, [x9]");                                       // detach the block from the descriptor first
    emitter.instruction("mov x0, x10");                                         // free() argument = the block
    emitter.bl_c("free");
    emitter.instruction("ldr x0, [sp, #0]");                                    // return the fd unchanged
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.label("__rt_ra_release_none");
    emitter.instruction("ret");                                                 // return with x0 = fd
}

/// `__rt_ra_retire_fd(x0 = fd) -> x0 = fd`: drops every per-fd read state a recycled
/// descriptor number must not inherit (read-ahead block, read/write filter ids, EOF flag,
/// chunk size). Process stdio (fd 0..2) is left alone because it is shared, not recycled.
fn emit_retire_fd_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_retire_fd ---");
    emitter.label_global("__rt_ra_retire_fd");
    emitter.instruction("cmp x0, #2");                                          // fd 0..2 (and negative failures) are never recycled
    emitter.instruction("b.le __rt_ra_retire_fd_skip");                         // leave process stdio and failed opens untouched
    emitter.instruction("sub sp, sp, #16");                                     // frame for the release call
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save frame pointer and return address
    emitter.instruction("mov x29, sp");                                         // establish the helper frame pointer
    emitter.instruction("bl __rt_ra_release");                                  // free buffered filtered bytes (x0 = fd preserved)
    for table in [FdTable::ReadFilters, FdTable::WriteFilters, FdTable::EofFlags] {
        fd_tables::emit_fd_slot_address(emitter, table, "x0", "x9", "x10");
        emitter.instruction("strb wzr, [x9]");                                  // the recycled descriptor starts unfiltered and not at EOF
    }
    fd_tables::emit_fd_slot_address(emitter, FdTable::ChunkSize, "x0", "x9", "x10");
    emitter.instruction("str xzr, [x9]");                                       // and with the default chunk size
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore frame pointer and return address
    emitter.instruction("add sp, sp, #16");                                     // release the frame
    emitter.label("__rt_ra_retire_fd_skip");
    emitter.instruction("ret");                                                 // return with x0 = fd
}

/// `__rt_ra_release_all()`: frees every read-ahead block and clears its entry (web reset).
fn emit_release_all_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_release_all ---");
    emitter.label_global("__rt_ra_release_all");
    emitter.instruction("sub sp, sp, #32");                                     // frame for the loop index across libc calls
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame pointer
    emitter.instruction("str xzr, [sp, #0]");                                   // start at fd 0
    emitter.label("__rt_ra_release_all_loop");
    abi::emit_symbol_address(emitter, "x9", FdTable::ReadAhead.symbol());
    emitter.instruction(&format!("ldr x10, [x9, #{DESC_CAP}]"));                // table capacity in descriptors
    emitter.instruction("ldr x11, [sp, #0]");                                   // current fd
    emitter.instruction("cmp x11, x10");                                        // past the allocated entries?
    emitter.instruction("b.hs __rt_ra_release_all_done");                       // every entry has been visited
    emitter.instruction(&format!("ldr x12, [x9, #{DESC_PTR}]"));                // entry block base
    emitter.instruction("add x12, x12, x11, lsl #3");                           // this fd's entry
    emitter.instruction("add x11, x11, #1");                                    // advance to the next fd
    emitter.instruction("str x11, [sp, #0]");                                   // persist the index across free()
    emitter.instruction("ldr x0, [x12]");                                       // read-ahead block of this fd
    emitter.instruction("cbz x0, __rt_ra_release_all_loop");                    // nothing buffered here
    emitter.instruction("str xzr, [x12]");                                      // detach the block before freeing it
    emitter.bl_c("free");
    emitter.instruction("b __rt_ra_release_all_loop");                          // visit the next entry
    emitter.label("__rt_ra_release_all_done");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.instruction("ret");                                                 // return to the web reset
}

// ---------------------------------------------------------------------------------------------
// x86_64 (System V)
// ---------------------------------------------------------------------------------------------

/// `__rt_ra_active(rdi = fd) -> rax = 1 when reads must go through the read-ahead buffer`.
/// Leaf; clobbers r9..r11.
fn emit_active_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_active ---");
    emitter.label_global("__rt_ra_active");
    emit_active_test(emitter, "rdi", ["r9", "r10", "r11"], "__rt_ra_active_yes_x86");
    emitter.instruction("xor eax, eax");                                        // unfiltered and nothing buffered: callers keep their raw path
    emitter.instruction("ret");                                                 // return the idle verdict
    emitter.label("__rt_ra_active_yes_x86");
    emitter.instruction("mov eax, 1");                                          // filtered or buffered: callers must read through the buffer
    emitter.instruction("ret");                                                 // return the active verdict
}

/// `__rt_ra_take(rdi = fd, rsi = dst, rdx = len) -> rax = bytes copied`. Leaf; clobbers
/// rcx, r8..r11.
fn emit_take_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_take ---");
    emitter.label_global("__rt_ra_take");
    emitter.instruction("cmp rdx, 1");                                          // does the caller want at least one byte?
    emitter.instruction("jl __rt_ra_take_none_x86");                            // non-positive requests copy nothing
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdi", "r9", "r10");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("test r9, r9");                                         // was this fd ever buffered?
    emitter.instruction("jz __rt_ra_take_none_x86");                            // no block: nothing to copy
    emitter.instruction(&format!("mov r10, QWORD PTR [r9 + {RA_RD}]"));         // read cursor
    emitter.instruction(&format!("mov r11, QWORD PTR [r9 + {RA_WR}]"));         // end cursor
    emitter.instruction("sub r11, r10");                                        // filtered bytes still waiting
    emitter.instruction("cmp r11, rdx");                                        // more waiting than requested?
    emitter.instruction("cmova r11, rdx");                                      // copy min(waiting, requested) bytes
    emitter.instruction("test r11, r11");                                       // anything left to copy?
    emitter.instruction("jz __rt_ra_take_none_x86");                            // the buffer is drained
    emitter.instruction(&format!("lea r8, [r9 + {RA_DATA}]"));                  // first data byte of the block
    emitter.instruction("add r8, r10");                                         // first unread filtered byte
    emitter.instruction("xor ecx, ecx");                                        // copy index
    emitter.label("__rt_ra_take_copy_x86");
    emitter.instruction("movzx eax, BYTE PTR [r8 + rcx]");                      // load one buffered byte
    emitter.instruction("mov BYTE PTR [rsi + rcx], al");                        // store it at the caller's destination
    emitter.instruction("inc rcx");                                             // advance the copy index
    emitter.instruction("cmp rcx, r11");                                        // copied every byte?
    emitter.instruction("jb __rt_ra_take_copy_x86");                            // keep copying
    emitter.instruction("add r10, r11");                                        // advance the read cursor past the copied bytes
    emitter.instruction(&format!("mov QWORD PTR [r9 + {RA_RD}], r10"));         // publish the new read cursor
    emitter.instruction("mov rax, r11");                                        // return the byte count copied
    emitter.instruction("ret");                                                 // return to the caller
    emitter.label("__rt_ra_take_none_x86");
    emitter.instruction("xor eax, eax");                                        // nothing copied
    emitter.instruction("ret");                                                 // return to the caller
}

/// `__rt_ra_fill(rdi = fd) -> rax = filtered bytes now buffered`. Only called with an empty
/// buffer.
fn emit_fill_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_fill ---");
    emitter.label_global("__rt_ra_fill");
    // Frame: [rbp-8] fd, [rbp-16] chunk pointer, [rbp-24] chunk length, [rbp-32] block.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // aligned slots for the fd, chunk, and block
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the fd across the raw read
    emitter.instruction(&format!("mov esi, {FILL_CHUNK}"));                     // read one PHP-sized chunk from the raw descriptor
    emitter.instruction("call __rt_fread_direct");                              // raw read + attached filter; rax/rdx = filtered chunk
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the filtered chunk pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the filtered chunk length
    emitter.instruction("test rdx, rdx");                                       // did the refill produce anything?
    emitter.instruction("jz __rt_ra_fill_ret_x86");                             // EOF, would-block, or swallowed chunk: nothing to buffer
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the fd for the block lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "r10", "r9", "r11");
    emitter.instruction("mov rdi, QWORD PTR [r9]");                             // current block of this fd (0 = none yet)
    emitter.instruction("mov rax, rdi");                                        // keep the block in rax for the reuse path
    emitter.instruction("test rdi, rdi");                                       // was a block allocated before?
    emitter.instruction("jz __rt_ra_fill_grow_x86");                            // first buffered chunk: allocate the block
    emitter.instruction(&format!("cmp QWORD PTR [rdi + {RA_CAP}], rdx"));       // does the chunk fit?
    emitter.instruction("jae __rt_ra_fill_have_x86");                           // reuse the block as is
    emitter.label("__rt_ra_fill_grow_x86");
    emitter.instruction(&format!("lea rsi, [rdx + {RA_DATA}]"));                // block size = header + chunk length
    emitter.instruction("call realloc");                                        // rax = grown block (rdi = old block or NULL)
    emitter.instruction("test rax, rax");                                       // did libc allocate?
    emitter.instruction("jz __rt_ra_fill_failed_x86");                          // libc refused: out-of-memory fatal
    emitter.instruction("mov rcx, QWORD PTR [rbp - 24]");                       // reload the chunk length
    emitter.instruction(&format!("mov QWORD PTR [rax + {RA_CAP}], rcx"));       // record the new data capacity
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the fd for the table write
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadAhead, "r10", "r11");
    emitter.instruction("mov QWORD PTR [r11], rax");                            // publish the block for this fd
    emitter.label("__rt_ra_fill_have_x86");
    emitter.instruction(&format!("mov QWORD PTR [rax + {RA_RD}], 0"));          // the read cursor restarts at the chunk start
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the chunk length
    emitter.instruction(&format!("mov QWORD PTR [rax + {RA_WR}], rdx"));        // the end cursor marks the chunk end
    emitter.instruction(&format!("lea rdi, [rax + {RA_DATA}]"));                // memcpy dest = block data
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // memcpy src = filtered chunk
    emitter.instruction("call memcpy");                                         // copy the filtered chunk into the block
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // filtered chunk pointer
    emitter.instruction("xor edx, edx");                                        // release the whole chunk window
    emitter.instruction("call __rt_concat_publish");                            // hand the chunk's scratch window back
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // filtered chunk pointer
    emitter.instruction("call __rt_decref_any");                                // release a heap-backed or user-filter chunk
    emitter.label("__rt_ra_fill_ret_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the buffered byte count
    emitter.instruction("add rsp, 32");                                         // release the slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller
    emitter.label("__rt_ra_fill_failed_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // chunk length that could not be buffered
    emitter.instruction(&format!("add rax, {RA_DATA}"));                        // rax = the byte size realloc refused
    emitter.instruction("jmp __rt_heap_allocation_failed");                     // unconditional cross-atom branch to the out-of-memory fatal
}

/// `__rt_ra_read_into(rdi = fd, rsi = dst, rdx = len) -> rax = bytes produced (0 at EOF)`.
fn emit_read_into_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_read_into ---");
    emitter.label_global("__rt_ra_read_into");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // aligned slots for the fd, destination, and length
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the fd
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the destination
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the requested length
    emitter.instruction("call __rt_ra_take");                                   // serve already-filtered bytes first
    emitter.instruction("test rax, rax");                                       // were bytes waiting?
    emitter.instruction("jnz __rt_ra_read_into_ret_x86");                       // yes: return them
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd
    emitter.instruction("call __rt_ra_fill");                                   // refill the empty buffer through the filter
    emitter.instruction("test rax, rax");                                       // did the refill produce anything?
    emitter.instruction("jz __rt_ra_read_into_ret_x86");                        // nothing produced: report 0 bytes
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload the destination
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the requested length
    emitter.instruction("call __rt_ra_take");                                   // serve the freshly filtered bytes
    emitter.label("__rt_ra_read_into_ret_x86");
    emitter.instruction("add rsp, 32");                                         // release the slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the byte count in rax
}

/// `__rt_ra_fread(rdi = fd, rsi = len) -> rax/rdx = filtered string`.
fn emit_fread_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_fread ---");
    emitter.label_global("__rt_ra_fread");
    emitter.instruction("cmp rsi, 1");                                          // does the caller request at least one byte?
    emitter.instruction("jge __rt_ra_fread_sized_x86");                         // positive requests read through the buffer
    emitter.instruction("jmp __rt_fread_direct");                               // keep the direct path's non-positive-length behavior
    emitter.label("__rt_ra_fread_sized_x86");
    // Frame: [rbp-8] fd, [rbp-16] requested length, [rbp-24] destination, [rbp-32] gathered.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // aligned slots for the read state
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the fd
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the requested length
    emitter.instruction("mov QWORD PTR [rbp - 32], 0");                         // nothing gathered yet
    emitter.instruction("mov rax, rsi");                                        // reserve room for the whole request
    emitter.instruction("call __rt_concat_reserve");                            // concat scratch or owned heap storage
    emitter.instruction("mov QWORD PTR [rbp - 24], rax");                       // save the destination
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // claim the whole requested window ...
    emitter.instruction("call __rt_concat_publish");                            // ... so refill chunks land after it
    emitter.label("__rt_ra_fread_loop_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd
    emitter.instruction("mov rsi, QWORD PTR [rbp - 24]");                       // destination start
    emitter.instruction("add rsi, QWORD PTR [rbp - 32]");                       // append after the gathered bytes
    emitter.instruction("mov rdx, QWORD PTR [rbp - 16]");                       // requested length
    emitter.instruction("sub rdx, QWORD PTR [rbp - 32]");                       // bytes still missing
    emitter.instruction("call __rt_ra_take");                                   // copy buffered filtered bytes
    emitter.instruction("add rax, QWORD PTR [rbp - 32]");                       // add the bytes gathered before
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // save the new total
    emitter.instruction("cmp rax, QWORD PTR [rbp - 16]");                       // request satisfied?
    emitter.instruction("jae __rt_ra_fread_done_x86");                          // yes: return the bytes
    emitter.instruction("test rax, rax");                                       // gathered anything yet?
    emitter.instruction("jz __rt_ra_fread_fill_x86");                           // nothing yet: always refill once
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd for the php:// wrapper lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::PhpWrapperFds, "rdi", "r9", "r10");
    emitter.instruction("cmp BYTE PTR [r9], 0");                                // _php_wrapper_fds[fd] (0 past the table)
    emitter.instruction("jne __rt_ra_fread_done_x86");                          // STDIN, php://fd/N, ...: never greedy, even on a file
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd for the seekability probe
    emitter.instruction("xor esi, esi");                                        // offset 0 ...
    emitter.instruction("mov edx, 1");                                          // ... from SEEK_CUR: a harmless position query
    emitter.instruction("call lseek");                                          // probe whether the descriptor is seekable
    emitter.instruction("cmp rax, 0");                                          // a negative result means a pipe or socket
    emitter.instruction("jl __rt_ra_fread_done_x86");                           // pipes and sockets return what is already gathered
    emitter.label("__rt_ra_fread_fill_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd
    emitter.instruction("call __rt_ra_fill");                                   // refill the empty buffer through the filter
    emitter.instruction("test rax, rax");                                       // did the refill produce anything?
    emitter.instruction("jnz __rt_ra_fread_loop_x86");                          // copy the fresh bytes
    emitter.label("__rt_ra_fread_done_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // result pointer
    emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // result length
    emitter.instruction("call __rt_concat_publish");                            // shrink the claimed window to the bytes returned
    emitter.instruction("add rsp, 32");                                         // release the slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the filtered string in rax/rdx
}

/// `__rt_ra_seek_prepare(rdi = fd, rsi = offset, rdx = whence) -> rsi = offset for lseek`.
/// Leaf; preserves rdi and rdx.
fn emit_seek_prepare_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_seek_prepare ---");
    emitter.label_global("__rt_ra_seek_prepare");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdi", "r9", "r10");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("test r9, r9");                                         // was this fd ever buffered?
    emitter.instruction("jz __rt_ra_seek_prepare_ret_x86");                     // nothing buffered: seek as requested
    emitter.instruction("cmp rdx, 1");                                          // SEEK_CUR?
    emitter.instruction("jne __rt_ra_seek_prepare_drop_x86");                   // absolute seeks need no rebasing
    emitter.instruction(&format!("mov r10, QWORD PTR [r9 + {RA_WR}]"));         // end cursor
    emitter.instruction(&format!("sub r10, QWORD PTR [r9 + {RA_RD}]"));         // unread filtered bytes the raw fd is ahead by
    emitter.instruction("sub rsi, r10");                                        // rebase the relative offset onto the raw position
    emitter.label("__rt_ra_seek_prepare_drop_x86");
    emitter.instruction(&format!("mov QWORD PTR [r9 + {RA_RD}], 0"));           // drop the buffered bytes ...
    emitter.instruction(&format!("mov QWORD PTR [r9 + {RA_WR}], 0"));           // ... the seek invalidates them
    emitter.label("__rt_ra_seek_prepare_ret_x86");
    emitter.instruction("ret");                                                 // return with rdi/rdx untouched and rsi rebased
}

/// `__rt_ra_tell_adjust(rdi = fd, rsi = raw position) -> rax = logical position`. Leaf.
fn emit_tell_adjust_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_tell_adjust ---");
    emitter.label_global("__rt_ra_tell_adjust");
    emitter.instruction("mov rax, rsi");                                        // default: the raw position is the logical one
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdi", "r9", "r10");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("test r9, r9");                                         // was this fd ever buffered?
    emitter.instruction("jz __rt_ra_tell_adjust_ret_x86");                      // nothing buffered
    emitter.instruction(&format!("mov r10, QWORD PTR [r9 + {RA_WR}]"));         // end cursor
    emitter.instruction(&format!("sub r10, QWORD PTR [r9 + {RA_RD}]"));         // unread filtered bytes the raw fd is ahead by
    emitter.instruction("sub rax, r10");                                        // report the position of the next unread byte
    emitter.label("__rt_ra_tell_adjust_ret_x86");
    emitter.instruction("ret");                                                 // return the logical position in rax
}

/// `__rt_ra_release(rdi = fd) -> rax = fd`: frees the block and clears the entry.
fn emit_release_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_release ---");
    emitter.label_global("__rt_ra_release");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdi", "r9", "r10");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("test r10, r10");                                       // is there a block to free?
    emitter.instruction("jz __rt_ra_release_none_x86");                         // nothing to free
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 16");                                         // aligned slot for the fd
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // keep the fd for the caller
    emitter.instruction("mov QWORD PTR [r9], 0");                               // detach the block from the descriptor first
    emitter.instruction("mov rdi, r10");                                        // free() argument = the block
    emitter.instruction("call free");                                           // return the block to libc
    emitter.instruction("mov rax, QWORD PTR [rbp - 8]");                        // return the fd unchanged
    emitter.instruction("add rsp, 16");                                         // release the slot
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return with rax = fd
    emitter.label("__rt_ra_release_none_x86");
    emitter.instruction("mov rax, rdi");                                        // return the fd unchanged
    emitter.instruction("ret");                                                 // return with rax = fd
}

/// `__rt_ra_retire_fd(rdi = fd) -> rax = fd`: see the AArch64 variant.
fn emit_retire_fd_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_retire_fd ---");
    emitter.label_global("__rt_ra_retire_fd");
    emitter.instruction("mov rax, rdi");                                        // the fd is the return value on every path
    emitter.instruction("cmp rdi, 2");                                          // fd 0..2 (and negative failures) are never recycled
    emitter.instruction("jle __rt_ra_retire_fd_skip_x86");                      // leave process stdio and failed opens untouched
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer (aligns the call)
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("call __rt_ra_release");                                // free buffered filtered bytes; rax = fd
    emitter.instruction("mov rdi, rax");                                        // keep the fd for the table clears
    for table in [FdTable::ReadFilters, FdTable::WriteFilters, FdTable::EofFlags] {
        fd_tables::emit_fd_slot_address(emitter, table, "rdi", "r9", "r10");
        emitter.instruction("mov BYTE PTR [r9], 0");                            // the recycled descriptor starts unfiltered and not at EOF
    }
    fd_tables::emit_fd_slot_address(emitter, FdTable::ChunkSize, "rdi", "r9", "r10");
    emitter.instruction("mov QWORD PTR [r9], 0");                               // and with the default chunk size
    emitter.instruction("mov rax, rdi");                                        // return the fd
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.label("__rt_ra_retire_fd_skip_x86");
    emitter.instruction("ret");                                                 // return with rax = fd
}

/// `__rt_ra_release_all()`: frees every read-ahead block and clears its entry (web reset).
fn emit_release_all_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_release_all ---");
    emitter.label_global("__rt_ra_release_all");
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 16");                                         // aligned slot for the loop index
    emitter.instruction("mov QWORD PTR [rbp - 8], 0");                          // start at fd 0
    emitter.label("__rt_ra_release_all_loop_x86");
    abi::emit_symbol_address(emitter, "r9", FdTable::ReadAhead.symbol());
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // current fd
    emitter.instruction(&format!("cmp r10, QWORD PTR [r9 + {DESC_CAP}]"));      // past the allocated entries?
    emitter.instruction("jae __rt_ra_release_all_done_x86");                    // every entry has been visited
    emitter.instruction(&format!("mov r11, QWORD PTR [r9 + {DESC_PTR}]"));      // entry block base
    emitter.instruction("lea r11, [r11 + r10 * 8]");                            // this fd's entry
    emitter.instruction("inc r10");                                             // advance to the next fd
    emitter.instruction("mov QWORD PTR [rbp - 8], r10");                        // persist the index across free()
    emitter.instruction("mov rdi, QWORD PTR [r11]");                            // read-ahead block of this fd
    emitter.instruction("test rdi, rdi");                                       // anything buffered here?
    emitter.instruction("jz __rt_ra_release_all_loop_x86");                     // nothing to free
    emitter.instruction("mov QWORD PTR [r11], 0");                              // detach the block before freeing it
    emitter.instruction("call free");                                           // return the block to libc
    emitter.instruction("jmp __rt_ra_release_all_loop_x86");                    // visit the next entry
    emitter.label("__rt_ra_release_all_done_x86");
    emitter.instruction("add rsp, 16");                                         // release the slot
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the web reset
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::{Platform, Target};

    fn emit_for(target: Target) -> String {
        let mut emitter = Emitter::new(target);
        emit_read_ahead(&mut emitter);
        emitter.output()
    }

    #[test]
    fn every_target_emits_the_read_ahead_helpers() {
        for target in [
            Target::new(Platform::MacOS, Arch::AArch64),
            Target::new(Platform::Linux, Arch::AArch64),
            Target::new(Platform::Linux, Arch::X86_64),
        ] {
            let asm = emit_for(target);
            for helper in [
                "__rt_ra_active",
                "__rt_ra_take",
                "__rt_ra_fill",
                "__rt_ra_read_into",
                "__rt_ra_fread",
                "__rt_ra_seek_prepare",
                "__rt_ra_tell_adjust",
                "__rt_ra_release",
                "__rt_ra_retire_fd",
                "__rt_ra_release_all",
            ] {
                assert!(asm.contains(&format!("{helper}:")), "{target:?} must define {helper}");
            }
            assert!(asm.contains("__rt_fread_direct"), "{target:?}: refills must bypass the fread dispatch");
        }
    }
}
