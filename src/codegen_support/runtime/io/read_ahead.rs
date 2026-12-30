//! Purpose:
//! Emits the per-descriptor filtered read-ahead helpers (`__rt_ra_*`). A stream with a read
//! filter is read the way PHP reads it: the raw descriptor is drained in 8 KiB chunks, each
//! chunk runs through the attached filter once, and every reader (`fread`, `fgetc`, `fgets`,
//! `fgetcsv`, `fscanf`, `stream_get_line`, `fpassthru`, `stream_copy_to_stream`, ...) consumes
//! the same filtered bytes, so mixed line and block reads stay consistent.
//!
//! Called from:
//! - `crate::codegen_support::runtime::emitters::emit_runtime()` via `crate::codegen_support::runtime::io`.
//! - `__rt_fread` (dispatch, which `stream_copy_to_stream` also reads through),
//!   `__rt_fgets`, `__rt_stream_get_line`, `__rt_fpassthru`, `__rt_fwrite`, `__rt_fd_write`,
//!   `__rt_pclose`, `__rt_mixed_free_deep`, the resource inventory reset, every stream
//!   opener, and the EIR fclose/fseek/rewind/ftell and `stream_get_contents` offset lowerers. `__rt_stream_select` reads the block layout.
//!
//! Key details:
//! - `FdTable::ReadAhead` holds one pointer per fd to a libc `realloc` block laid out as
//!   `[0] read offset`, `[8] end offset`, `[16] data capacity`, `[24] logical position at the
//!   buffer end`, `[32] raw offset where the last refill ended (-1 when unseekable)`,
//!   `[40..] filtered bytes`. The block is process metadata outside the PHP heap (like the fd
//!   tables themselves), so heap-debug accounting never sees it.
//! - The logical position is PHP's `stream->position`: filtered bytes handed to PHP code.
//!   `ftell()` reports it, `fseek(SEEK_CUR)` is relative to it, and a write first moves the
//!   raw offset back to it (`__rt_ra_before_write`). Raw bytes read past the buffer after the
//!   filter is removed count one-to-one.
//! - `__rt_ra_lseek` seeks like PHP's buffered `_php_stream_seek`: a forward seek inside the
//!   buffered bytes only advances the read cursor; otherwise the raw seek runs and the buffer
//!   is dropped only once it succeeded.
//! - A refill reads `stream_set_chunk_size()` bytes (8 KiB by default). A chunk the filter
//!   swallows whole is not EOF (`_stream_last_raw_read` tells them apart), so the refill keeps
//!   reading until the filter produces bytes or the raw read itself returns nothing.
//! - Every way a descriptor number can be recycled drops the buffer: `fclose`/`pclose`,
//!   implicit closes (a stream resource freed without `fclose`), every opener on success
//!   (`__rt_ra_retire_fd`, which also clears the per-fd filter/EOF/chunk scalars), and the web
//!   request reset (`__rt_ra_release_all`), so a reused fd never serves stale bytes.
//! - A descriptor is "active" when it has a read filter attached or still holds unread
//!   filtered bytes (a filter removed mid-stream keeps its already-filtered bytes, as in PHP).
//!   Unfiltered descriptors with an empty buffer keep the original direct read paths.
//! - A refill's raw read may set the EOF flag while the bytes it produced are still buffered
//!   (`__rt_fread_direct` keeps PHP's greedy plain-file read, whose zero-byte follow-up marks
//!   EOF). `feof()` and `stream_get_meta_data()` therefore report end of file only once the
//!   buffer is empty too (`emit_buffered_bytes_test`), like PHP's `_php_stream_eof()`.
//! - `__rt_ra_fread` is greedy (keeps refilling until the request is met or EOF) only for
//!   seekable descriptors, mirroring PHP's plain-file/memory/temp read loop; pipes, sockets and
//!   the `php://` descriptor streams tagged in `_php_wrapper_fds` (STDIN, `php://fd/N`, ...)
//!   return what one refill produced instead of blocking for more.

use crate::codegen_support::abi;
use crate::codegen_support::fd_tables::{self, FdTable, DESC_CAP, DESC_PTR};
use crate::codegen_support::{emit::Emitter, platform::Arch};

/// Raw bytes requested per refill when no `stream_set_chunk_size()` is set (PHP's default).
const FILL_CHUNK: usize = 8192;
/// Byte offset of the read cursor inside a read-ahead block.
const RA_RD: usize = 0;
/// Byte offset of the end-of-data cursor inside a read-ahead block.
const RA_WR: usize = 8;
/// Byte offset of the data capacity inside a read-ahead block.
const RA_CAP: usize = 16;
/// Byte offset of the logical stream position at the buffer end (PHP's `stream->position`
/// plus the unread bytes).
const RA_LEND: usize = 24;
/// Byte offset of the raw descriptor offset where the last refill ended (-1 when unseekable).
const RA_RMARK: usize = 32;
/// Byte offset of the first buffered byte inside a read-ahead block.
const RA_DATA: usize = 40;
/// Raw (pre-filter) byte count of the last `__rt_fread_direct` read, so a refill can tell a
/// chunk the filter swallowed from EOF.
pub(crate) const RAW_COUNT_SYMBOL: &str = "_stream_last_raw_read";

/// Emits every read-ahead helper for the current target.
pub fn emit_read_ahead(emitter: &mut Emitter) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emit_active_aarch64(emitter);
            emit_take_aarch64(emitter);
            emit_fill_aarch64(emitter);
            emit_read_into_aarch64(emitter);
            emit_fread_aarch64(emitter);
            emit_lseek_aarch64(emitter);
            emit_tell_adjust_aarch64(emitter);
            emit_before_write_aarch64(emitter);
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
            emit_lseek_x86_64(emitter);
            emit_tell_adjust_x86_64(emitter);
            emit_before_write_x86_64(emitter);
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

/// Emits the inline "does this fd still hold unread filtered bytes?" test.
///
/// Branches to `buffered_label` when the fd in `fd` has a read-ahead block whose read cursor
/// is below its end cursor, and falls through otherwise. `feof()` and
/// `stream_get_meta_data()` use it so a stream is never reported at end of file while bytes
/// remain buffered, as PHP's `_php_stream_eof()` checks its read buffer before the EOF flag.
/// Clobbers `r1`..`r3` (distinct from `fd`) and the flags.
pub(crate) fn emit_buffered_bytes_test(emitter: &mut Emitter, fd: &str, regs: [&str; 3], buffered_label: &str) {
    let [r1, r2, r3] = regs;
    let empty_label = format!("{buffered_label}_empty");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, fd, r1, r2);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {r1}, [{r1}]"));                  // read-ahead block of this fd (0 = never buffered)
            emitter.instruction(&format!("cbz {r1}, {empty_label}"));           // no block: nothing buffered
            emitter.instruction(&format!("ldp {r2}, {r3}, [{r1}, #{RA_RD}]"));  // load the read and end cursors
            emitter.instruction(&format!("cmp {r2}, {r3}"));                    // are filtered bytes still waiting?
            emitter.instruction(&format!("b.lo {buffered_label}"));             // unread bytes: the stream is not at end of file
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {r1}, QWORD PTR [{r1}]"));        // read-ahead block of this fd (0 = never buffered)
            emitter.instruction(&format!("test {r1}, {r1}"));                   // was this fd ever buffered?
            emitter.instruction(&format!("jz {empty_label}"));                  // no block: nothing buffered
            emitter.instruction(&format!("mov {r3}, QWORD PTR [{r1} + {RA_RD}]")); // load the read cursor
            emitter.instruction(&format!("cmp {r3}, QWORD PTR [{r1} + {RA_WR}]")); // are filtered bytes still waiting?
            emitter.instruction(&format!("jb {buffered_label}"));               // unread bytes: the stream is not at end of file
        }
    }
    emitter.label(&empty_label);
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
/// Emits `lseek(x0, x1, x2)` and normalizes the result: x0 = new offset, or -1 on failure.
/// Clobbers the syscall registers only.
fn emit_lseek_normalized_aarch64(emitter: &mut Emitter, ok_label: &str) {
    emitter.syscall(199);
    if emitter.platform.needs_cmp_before_error_branch() {
        emitter.instruction("cmp x0, #0");                                      // Linux: a negative lseek result means failure
    }
    emitter.instruction(&emitter.platform.branch_on_syscall_success(ok_label)); // keep the new offset on success
    emitter.instruction("mov x0, #-1");                                         // pipes, sockets, and errors report -1
    emitter.label(ok_label);
}

/// `__rt_ra_fill(x0 = fd) -> x0 = filtered bytes now buffered (0 at EOF or on a would-block
/// miss)`. Only called with an empty buffer. A chunk the filter swallows whole is not EOF: the
/// refill keeps reading until the filter produces bytes or the raw read itself returns nothing.
fn emit_fill_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_fill ---");
    emitter.label_global("__rt_ra_fill");
    // Frame: [0] fd, [8] chunk pointer, [16] chunk length, [24] block, [32] raw offset (-1 when
    // unseekable), [40] raw bytes of the last read, [48] x29/x30.
    emitter.instruction("sub sp, sp, #64");                                     // frame for the fd, the filtered chunk, and the position state
    emitter.instruction("stp x29, x30, [sp, #48]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #48");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the fd across the raw reads
    emitter.instruction("mov x1, #0");                                          // offset 0 ...
    emitter.instruction("mov x2, #1");                                          // ... from SEEK_CUR: where the next raw byte comes from
    emit_lseek_normalized_aarch64(emitter, "__rt_ra_fill_pos_ok");
    emitter.instruction("str x0, [sp, #32]");                                   // raw offset before this refill (-1 for pipes and sockets)
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd for the block lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x10, [x9]");                                       // current block of this fd (0 = none yet)
    emitter.instruction("cbnz x10, __rt_ra_fill_have_block");                   // reuse the existing block and its position state
    // -- first refill: a header-only block that starts at the current raw offset --
    emitter.instruction("mov x0, #0");                                          // realloc(NULL, ...) allocates
    emitter.instruction(&format!("mov x1, #{RA_DATA}"));                        // header only; data capacity grows on demand
    emitter.bl_c("realloc");
    emitter.instruction("cbz x0, __rt_ra_fill_header_failed");                  // libc refused: out-of-memory fatal
    emitter.instruction(&format!("str xzr, [x0, #{RA_RD}]"));                   // nothing buffered yet ...
    emitter.instruction(&format!("str xzr, [x0, #{RA_WR}]"));                   // ... in an empty block ...
    emitter.instruction(&format!("str xzr, [x0, #{RA_CAP}]"));                  // ... with no data capacity
    emitter.instruction("ldr x10, [sp, #32]");                                  // raw offset before this refill
    emitter.instruction(&format!("str x10, [x0, #{RA_LEND}]"));                 // the logical position starts at the raw one
    emitter.instruction(&format!("str x10, [x0, #{RA_RMARK}]"));                // and so does the raw mark
    emitter.instruction("str x0, [sp, #24]");                                   // keep the block across the table write
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload the fd for the table write
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadAhead, "x1", "x9");
    emitter.instruction("ldr x0, [sp, #24]");                                   // reload the block
    emitter.instruction("str x0, [x9]");                                        // publish the block for this fd
    emitter.instruction("b __rt_ra_fill_read");                                 // read the first chunk
    emitter.label("__rt_ra_fill_have_block");
    // -- raw bytes read past the buffer since the last refill count one-to-one --
    emitter.instruction(&format!("ldr x11, [x10, #{RA_RMARK}]"));               // raw offset where the last refill ended
    emitter.instruction("ldr x12, [sp, #32]");                                  // raw offset now
    emitter.instruction("tbnz x11, #63, __rt_ra_fill_mark");                    // unseekable: no position to carry
    emitter.instruction("tbnz x12, #63, __rt_ra_fill_mark");                    // unseekable: no position to carry
    emitter.instruction("sub x13, x12, x11");                                   // raw bytes consumed outside the buffer
    emitter.instruction(&format!("ldr x14, [x10, #{RA_LEND}]"));                // logical position at the buffer end
    emitter.instruction("add x14, x14, x13");                                   // advance it by those raw bytes
    emitter.instruction(&format!("str x14, [x10, #{RA_LEND}]"));                // publish the carried logical position
    emitter.label("__rt_ra_fill_mark");
    emitter.instruction(&format!("str x12, [x10, #{RA_RMARK}]"));               // the raw mark restarts at the current offset
    emitter.label("__rt_ra_fill_read");
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd for the chunk-size lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ChunkSize, "x0", "x9", "x10");
    emitter.instruction("ldr x1, [x9]");                                        // stream_set_chunk_size() value (0 = default)
    emitter.instruction("cmp x1, #1");                                          // was a chunk size configured?
    emitter.instruction("b.ge __rt_ra_fill_chunk_ok");                          // use the configured chunk size
    emitter.instruction(&format!("mov x1, #{FILL_CHUNK}"));                     // PHP's default 8 KiB chunk
    emitter.label("__rt_ra_fill_chunk_ok");
    emitter.instruction("bl __rt_fread_direct");                                // raw read + attached filter; x1/x2 = filtered chunk
    emitter.instruction("str x1, [sp, #8]");                                    // save the filtered chunk pointer
    emitter.instruction("str x2, [sp, #16]");                                   // save the filtered chunk length
    abi::emit_load_symbol_to_reg(emitter, "x9", RAW_COUNT_SYMBOL, 0);
    emitter.instruction("str x9, [sp, #40]");                                   // raw bytes the read consumed before filtering
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd: a PHP filter may have closed it
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x10, [x9]");                                       // current block of this fd
    emitter.instruction("str x10, [sp, #24]");                                  // keep it for the copy
    emitter.instruction("cbz x10, __rt_ra_fill_gone");                          // the stream was released during the filter call
    emitter.instruction(&format!("ldr x11, [x10, #{RA_RMARK}]"));               // raw mark before the read
    emitter.instruction("tbnz x11, #63, __rt_ra_fill_marked");                  // unseekable: nothing to advance
    emitter.instruction("ldr x12, [sp, #40]");                                  // raw bytes just read
    emitter.instruction("add x11, x11, x12");                                   // the raw mark follows the descriptor offset
    emitter.instruction(&format!("str x11, [x10, #{RA_RMARK}]"));               // publish the advanced raw mark
    emitter.label("__rt_ra_fill_marked");
    emitter.instruction("ldr x2, [sp, #16]");                                   // filtered chunk length
    emitter.instruction("cbz x2, __rt_ra_fill_empty");                          // nothing to buffer from this read
    emitter.instruction(&format!("ldr x11, [x10, #{RA_CAP}]"));                 // current data capacity
    emitter.instruction("cmp x11, x2");                                         // does the chunk fit?
    emitter.instruction("b.hs __rt_ra_fill_have");                              // reuse the block as is
    emitter.instruction("mov x0, x10");                                         // realloc the existing block
    emitter.instruction(&format!("add x1, x2, #{RA_DATA}"));                    // block size = header + chunk length
    emitter.bl_c("realloc");
    emitter.instruction("cbz x0, __rt_ra_fill_failed");                         // libc refused: out-of-memory fatal
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the chunk length
    emitter.instruction(&format!("str x2, [x0, #{RA_CAP}]"));                   // record the new data capacity
    emitter.instruction("str x0, [sp, #24]");                                   // keep the block across the table write
    emitter.instruction("ldr x1, [sp, #0]");                                    // reload the fd for the table write
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadAhead, "x1", "x9");
    emitter.instruction("ldr x10, [sp, #24]");                                  // reload the block
    emitter.instruction("str x10, [x9]");                                       // publish the grown block for this fd
    emitter.label("__rt_ra_fill_have");
    emitter.instruction(&format!("str xzr, [x10, #{RA_RD}]"));                  // the read cursor restarts at the chunk start
    emitter.instruction("ldr x2, [sp, #16]");                                   // reload the chunk length
    emitter.instruction(&format!("str x2, [x10, #{RA_WR}]"));                   // the end cursor marks the chunk end
    emitter.instruction(&format!("ldr x11, [x10, #{RA_LEND}]"));                // logical position at the old buffer end
    emitter.instruction("add x11, x11, x2");                                    // the new bytes extend the logical stream
    emitter.instruction(&format!("str x11, [x10, #{RA_LEND}]"));                // publish the logical position at the buffer end
    emitter.instruction(&format!("add x0, x10, #{RA_DATA}"));                   // memcpy dest = block data
    emitter.instruction("ldr x1, [sp, #8]");                                    // memcpy src = filtered chunk
    emitter.bl_c("memcpy");
    emitter.instruction("bl __rt_ra_fill_drop_chunk");                          // release the filtered chunk
    emitter.instruction("ldr x0, [sp, #16]");                                   // return the buffered byte count
    emitter.instruction("b __rt_ra_fill_ret");                                  // common epilogue
    emitter.label("__rt_ra_fill_empty");
    emitter.instruction("bl __rt_ra_fill_drop_chunk");                          // release the empty filtered chunk
    emitter.instruction("ldr x9, [sp, #40]");                                   // raw bytes behind the empty chunk
    emitter.instruction("cbnz x9, __rt_ra_fill_read");                          // the filter swallowed real bytes: read on
    emitter.instruction("mov x0, #0");                                          // raw EOF or a would-block miss
    emitter.instruction("b __rt_ra_fill_ret");                                  // common epilogue
    emitter.label("__rt_ra_fill_gone");
    emitter.instruction("bl __rt_ra_fill_drop_chunk");                          // release the chunk of the vanished stream
    emitter.instruction("mov x0, #0");                                          // nothing is buffered for a released stream
    emitter.label("__rt_ra_fill_ret");
    emitter.instruction("ldp x29, x30, [sp, #48]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #64");                                     // release the frame
    emitter.instruction("ret");                                                 // return to the caller
    emitter.label("__rt_ra_fill_failed");
    emitter.instruction("ldr x0, [sp, #16]");                                   // chunk length that could not be buffered
    emitter.instruction(&format!("add x0, x0, #{RA_DATA}"));                    // x0 = the byte size realloc refused
    emitter.instruction("b __rt_heap_allocation_failed");                       // unconditional cross-atom branch to the out-of-memory fatal
    emitter.label("__rt_ra_fill_header_failed");
    emitter.instruction(&format!("mov x0, #{RA_DATA}"));                        // x0 = the header size realloc refused
    emitter.instruction("b __rt_heap_allocation_failed");                       // unconditional cross-atom branch to the out-of-memory fatal
    // -- local subroutine: hand the chunk at [caller sp + 8] back to the scratch/heap owner --
    emitter.label("__rt_ra_fill_drop_chunk");
    emitter.instruction("stp x29, x30, [sp, #-16]!");                           // save the subroutine linkage
    emitter.instruction("mov x29, sp");                                         // establish the subroutine frame
    emitter.instruction("ldr x1, [sp, #24]");                                   // filtered chunk pointer from the caller frame
    emitter.instruction("cbz x1, __rt_ra_fill_drop_done");                      // no chunk storage to release
    emitter.instruction("mov x2, #0");                                          // release the whole chunk window
    emitter.instruction("bl __rt_concat_publish");                              // hand the chunk's scratch window back
    emitter.instruction("ldr x0, [sp, #24]");                                   // filtered chunk pointer
    emitter.instruction("bl __rt_decref_any");                                  // release a heap-backed or user-filter chunk
    emitter.label("__rt_ra_fill_drop_done");
    emitter.instruction("ldp x29, x30, [sp], #16");                             // restore the subroutine linkage
    emitter.instruction("ret");                                                 // back into the refill
}

/// `__rt_ra_lseek(x0 = fd, x1 = offset, x2 = whence) -> x0 = new offset, or -1 on failure`.
/// Seeks the way PHP does on a buffered stream: `SEEK_CUR` is relative to the logical position,
/// a forward seek that lands inside the buffered bytes just skips them, and the buffer is
/// dropped only once the raw `lseek()` has succeeded (a failed seek on a pipe keeps it).
fn emit_lseek_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_lseek ---");
    emitter.label_global("__rt_ra_lseek");
    // Frame: [0] fd, [8] offset, [16] whence, [24] logical position / result, [32] x29/x30.
    emitter.instruction("sub sp, sp, #48");                                     // frame for the seek arguments
    emitter.instruction("stp x29, x30, [sp, #32]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #32");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the fd
    emitter.instruction("str x1, [sp, #8]");                                    // save the requested offset
    emitter.instruction("str x2, [sp, #16]");                                   // save the requested whence
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x9, [x9]");                                        // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("cbz x9, __rt_ra_lseek_raw");                           // never buffered: the raw offset is the logical one
    emitter.instruction("cmp x2, #2");                                          // SEEK_SET, SEEK_CUR or SEEK_END?
    emitter.instruction("b.ls __rt_ra_lseek_whence_ok");                        // yes: a seek mode the buffer can rebase
    emitter.instruction("mov x0, #-1");                                         // any other mode fails before the buffer or descriptor moves
    emitter.instruction("b __rt_ra_lseek_ret");                                 // report the rejected seek
    emitter.label("__rt_ra_lseek_whence_ok");
    // -- SEEK_CUR forward inside the buffered bytes: skip them without asking the descriptor --
    emitter.instruction("cmp x2, #1");                                          // SEEK_CUR?
    emitter.instruction("b.ne __rt_ra_lseek_not_cur");                          // other seeks need the logical position
    emitter.instruction("cmp x1, #1");                                          // a forward move?
    emitter.instruction("b.lt __rt_ra_lseek_not_cur");                          // zero or backward moves reseek the descriptor
    emitter.instruction(&format!("ldp x10, x11, [x9, #{RA_RD}]"));              // read and end cursors
    emitter.instruction("sub x12, x11, x10");                                   // buffered bytes still unread
    emitter.instruction("cmp x1, x12");                                         // does the move stay inside the buffer?
    emitter.instruction("b.hi __rt_ra_lseek_not_cur");                          // no: reseek the descriptor
    emitter.instruction("add x10, x10, x1");                                    // skip the buffered bytes
    emitter.instruction(&format!("str x10, [x9, #{RA_RD}]"));                   // publish the advanced read cursor
    emitter.instruction("mov x0, #0");                                          // success (works on pipes and sockets too)
    emitter.instruction("b __rt_ra_lseek_ret");                                 // the descriptor itself did not move
    emitter.label("__rt_ra_lseek_not_cur");
    emitter.instruction("cmp x2, #2");                                          // SEEK_END?
    emitter.instruction("b.eq __rt_ra_lseek_raw");                              // end-relative seeks need no logical rebasing
    emitter.instruction("mov x1, #0");                                          // offset 0 ...
    emitter.instruction("mov x2, #1");                                          // ... from SEEK_CUR: query the raw offset
    emit_lseek_normalized_aarch64(emitter, "__rt_ra_lseek_cur_ok");
    emitter.instruction("tbnz x0, #63, __rt_ra_lseek_ret");                     // unseekable: fail and keep the buffered bytes
    emitter.instruction("mov x1, x0");                                          // raw offset
    emitter.instruction("ldr x0, [sp, #0]");                                    // fd
    emitter.instruction("bl __rt_ra_tell_adjust");                              // x0 = logical position of the next unread byte
    emitter.instruction("str x0, [sp, #24]");                                   // keep the logical position
    emitter.instruction("ldr x1, [sp, #8]");                                    // requested offset
    emitter.instruction("ldr x2, [sp, #16]");                                   // requested whence
    emitter.instruction("cmp x2, #1");                                          // SEEK_CUR?
    emitter.instruction("b.ne __rt_ra_lseek_target");                           // SEEK_SET offsets are already absolute
    emitter.instruction("add x1, x1, x0");                                      // SEEK_CUR is relative to the logical position
    emitter.label("__rt_ra_lseek_target");
    emitter.instruction("str x1, [sp, #8]");                                    // absolute logical target
    emitter.instruction("str xzr, [sp, #16]");                                  // a raw seek, if needed, uses SEEK_SET
    // -- a forward seek inside the buffered bytes only advances the read cursor --
    emitter.instruction("subs x11, x1, x0");                                    // distance from the logical position
    emitter.instruction("b.le __rt_ra_lseek_raw");                              // backward or zero moves reseek the descriptor
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x9, [x9]");                                        // read-ahead block
    emitter.instruction(&format!("ldp x12, x13, [x9, #{RA_RD}]"));              // read and end cursors
    emitter.instruction("sub x14, x13, x12");                                   // buffered bytes still unread
    emitter.instruction("cmp x11, x14");                                        // does the target land inside the buffer?
    emitter.instruction("b.hi __rt_ra_lseek_raw");                              // no: reseek the descriptor
    emitter.instruction("add x12, x12, x11");                                   // skip the buffered bytes up to the target
    emitter.instruction(&format!("str x12, [x9, #{RA_RD}]"));                   // publish the advanced read cursor
    emitter.instruction("ldr x0, [sp, #8]");                                    // return the logical target
    emitter.instruction("b __rt_ra_lseek_ret");                                 // the descriptor itself did not move
    emitter.label("__rt_ra_lseek_raw");
    emitter.instruction("ldr x0, [sp, #0]");                                    // fd
    emitter.instruction("ldr x1, [sp, #8]");                                    // offset
    emitter.instruction("ldr x2, [sp, #16]");                                   // whence
    emit_lseek_normalized_aarch64(emitter, "__rt_ra_lseek_raw_ok");
    emitter.instruction("tbnz x0, #63, __rt_ra_lseek_ret");                     // failed: keep the buffered bytes
    emitter.instruction("str x0, [sp, #24]");                                   // keep the new offset
    emitter.instruction("ldr x0, [sp, #0]");                                    // reload the fd
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x9, [x9]");                                        // read-ahead block
    emitter.instruction("ldr x0, [sp, #24]");                                   // new offset
    emitter.instruction("cbz x9, __rt_ra_lseek_ret");                           // never buffered
    emitter.instruction(&format!("str xzr, [x9, #{RA_RD}]"));                   // drop the buffered bytes ...
    emitter.instruction(&format!("str xzr, [x9, #{RA_WR}]"));                   // ... the descriptor moved
    emitter.instruction(&format!("str x0, [x9, #{RA_LEND}]"));                  // the logical position restarts here
    emitter.instruction(&format!("str x0, [x9, #{RA_RMARK}]"));                 // and so does the raw mark
    emitter.label("__rt_ra_lseek_ret");
    emitter.instruction("ldp x29, x30, [sp, #32]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #48");                                     // release the frame
    emitter.instruction("ret");                                                 // return the new offset or -1
}

/// `__rt_ra_before_write(x0 = fd)`: before a write on a descriptor with unread buffered bytes,
/// move the raw offset back to the logical position and drop the buffer, as PHP does; an
/// unseekable descriptor (socket, pipe) keeps its buffered bytes. A drained block stays, so
/// the bytes written count one-to-one on top of the logical position. Clobbers caller-saved
/// registers.
fn emit_before_write_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_before_write ---");
    emitter.label_global("__rt_ra_before_write");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("ldr x9, [x9]");                                        // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("cbz x9, __rt_ra_before_write_none");                   // the common unbuffered case returns at once
    emitter.instruction("sub sp, sp, #32");                                     // frame for the fd
    emitter.instruction("stp x29, x30, [sp, #16]");                             // save frame pointer and return address
    emitter.instruction("add x29, sp, #16");                                    // establish the helper frame pointer
    emitter.instruction("str x0, [sp, #0]");                                    // save the fd
    emitter.instruction(&format!("ldp x10, x11, [x9, #{RA_RD}]"));              // read and end cursors
    emitter.instruction("cmp x10, x11");                                        // unread filtered bytes?
    emitter.instruction("b.hs __rt_ra_before_write_ret");                       // drained: keep the block so ftell() stays logical
    emitter.instruction("mov x1, #0");                                          // offset 0 ...
    emitter.instruction("mov x2, #1");                                          // ... from SEEK_CUR: query the raw offset
    emit_lseek_normalized_aarch64(emitter, "__rt_ra_before_write_cur_ok");
    emitter.instruction("tbnz x0, #63, __rt_ra_before_write_ret");              // unseekable: reads and writes are independent
    emitter.instruction("mov x1, x0");                                          // raw offset
    emitter.instruction("ldr x0, [sp, #0]");                                    // fd
    emitter.instruction("bl __rt_ra_tell_adjust");                              // x0 = logical position
    emitter.instruction("mov x1, x0");                                          // seek the raw descriptor ...
    emitter.instruction("ldr x0, [sp, #0]");                                    // ... of this fd ...
    emitter.instruction("mov x2, #0");                                          // ... to the logical position (SEEK_SET)
    emit_lseek_normalized_aarch64(emitter, "__rt_ra_before_write_set_ok");
    emitter.instruction("ldr x0, [sp, #0]");                                    // fd
    emitter.instruction("bl __rt_ra_release");                                  // the write invalidates the buffered bytes
    emitter.label("__rt_ra_before_write_ret");
    emitter.instruction("ldp x29, x30, [sp, #16]");                             // restore frame pointer and return address
    emitter.instruction("add sp, sp, #32");                                     // release the frame
    emitter.label("__rt_ra_before_write_none");
    emitter.instruction("ret");                                                 // return to the writer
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

/// `__rt_ra_tell_adjust(x0 = fd, x1 = raw position) -> x0 = logical position`. Leaf.
/// The logical position counts filtered bytes handed to PHP (PHP's `stream->position`):
/// the logical position at the buffer end, minus the unread bytes, plus raw bytes read past
/// the buffer since the last refill.
fn emit_tell_adjust_aarch64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_tell_adjust ---");
    emitter.label_global("__rt_ra_tell_adjust");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "x0", "x9", "x10");
    emitter.instruction("mov x0, x1");                                          // default: the raw position is the logical one
    emitter.instruction("tbnz x0, #63, __rt_ra_tell_adjust_ret");               // a failed raw query stays a failure
    emitter.instruction("ldr x9, [x9]");                                        // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("cbz x9, __rt_ra_tell_adjust_ret");                     // nothing buffered
    emitter.instruction(&format!("ldr x10, [x9, #{RA_RMARK}]"));                // raw offset where the last refill ended
    emitter.instruction("tbnz x10, #63, __rt_ra_tell_adjust_ret");              // no position was tracked
    emitter.instruction("sub x0, x1, x10");                                     // raw bytes read past the buffer
    emitter.instruction(&format!("ldr x10, [x9, #{RA_LEND}]"));                 // logical position at the buffer end
    emitter.instruction("add x0, x0, x10");                                     // logical position past those raw bytes
    emitter.instruction(&format!("ldp x10, x11, [x9, #{RA_RD}]"));              // read and end cursors
    emitter.instruction("sub x11, x11, x10");                                   // filtered bytes still unread
    emitter.instruction("sub x0, x0, x11");                                     // the next unread byte is that far back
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
/// `__rt_ra_fill(rdi = fd) -> rax = filtered bytes now buffered`. See the AArch64 variant.
fn emit_fill_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_fill ---");
    emitter.label_global("__rt_ra_fill");
    // Frame: [rbp-8] fd, [rbp-16] chunk pointer, [rbp-24] chunk length, [rbp-32] block,
    // [rbp-40] raw offset (-1 when unseekable), [rbp-48] raw bytes of the last read.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 48");                                         // aligned slots for the fd, chunk, and position state
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the fd across the raw reads
    emitter.instruction("xor esi, esi");                                        // offset 0 ...
    emitter.instruction("mov edx, 1");                                          // ... from SEEK_CUR: where the next raw byte comes from
    emitter.instruction("call lseek");                                          // rax = raw offset, or -1 for pipes and sockets
    emitter.instruction("mov QWORD PTR [rbp - 40], rax");                       // raw offset before this refill
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the fd for the block lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "r10", "r9", "r11");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // current block of this fd (0 = none yet)
    emitter.instruction("test r10, r10");                                       // was a block allocated before?
    emitter.instruction("jnz __rt_ra_fill_have_block_x86");                     // reuse the existing block and its position state
    // -- first refill: a header-only block that starts at the current raw offset --
    emitter.instruction("xor edi, edi");                                        // realloc(NULL, ...) allocates
    emitter.instruction(&format!("mov esi, {RA_DATA}"));                        // header only; data capacity grows on demand
    emitter.instruction("call realloc");                                        // rax = new header-only block
    emitter.instruction("test rax, rax");                                       // did libc allocate?
    emitter.instruction("jz __rt_ra_fill_header_failed_x86");                   // libc refused: out-of-memory fatal
    emitter.instruction(&format!("mov QWORD PTR [rax + {RA_RD}], 0"));          // nothing buffered yet ...
    emitter.instruction(&format!("mov QWORD PTR [rax + {RA_WR}], 0"));          // ... in an empty block ...
    emitter.instruction(&format!("mov QWORD PTR [rax + {RA_CAP}], 0"));         // ... with no data capacity
    emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                       // raw offset before this refill
    emitter.instruction(&format!("mov QWORD PTR [rax + {RA_LEND}], rcx"));      // the logical position starts at the raw one
    emitter.instruction(&format!("mov QWORD PTR [rax + {RA_RMARK}], rcx"));     // and so does the raw mark
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the block across the table write
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the fd for the table write
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadAhead, "r10", "r11");
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // reload the block
    emitter.instruction("mov QWORD PTR [r11], rax");                            // publish the block for this fd
    emitter.instruction("jmp __rt_ra_fill_read_x86");                           // read the first chunk
    emitter.label("__rt_ra_fill_have_block_x86");
    // -- raw bytes read past the buffer since the last refill count one-to-one --
    emitter.instruction(&format!("mov r11, QWORD PTR [r10 + {RA_RMARK}]"));     // raw offset where the last refill ended
    emitter.instruction("mov rcx, QWORD PTR [rbp - 40]");                       // raw offset now
    emitter.instruction("test r11, r11");                                       // was a position tracked?
    emitter.instruction("js __rt_ra_fill_mark_x86");                            // unseekable: no position to carry
    emitter.instruction("test rcx, rcx");                                       // is the descriptor seekable now?
    emitter.instruction("js __rt_ra_fill_mark_x86");                            // unseekable: no position to carry
    emitter.instruction("mov rax, rcx");                                        // raw offset now
    emitter.instruction("sub rax, r11");                                        // raw bytes consumed outside the buffer
    emitter.instruction(&format!("add QWORD PTR [r10 + {RA_LEND}], rax"));      // carry them into the logical position
    emitter.label("__rt_ra_fill_mark_x86");
    emitter.instruction(&format!("mov QWORD PTR [r10 + {RA_RMARK}], rcx"));     // the raw mark restarts at the current offset
    emitter.label("__rt_ra_fill_read_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd for the chunk-size lookup
    fd_tables::emit_fd_slot_address(emitter, FdTable::ChunkSize, "rdi", "r9", "r10");
    emitter.instruction("mov rsi, QWORD PTR [r9]");                             // stream_set_chunk_size() value (0 = default)
    emitter.instruction("cmp rsi, 1");                                          // was a chunk size configured?
    emitter.instruction("jge __rt_ra_fill_chunk_ok_x86");                       // use the configured chunk size
    emitter.instruction(&format!("mov esi, {FILL_CHUNK}"));                     // PHP's default 8 KiB chunk
    emitter.label("__rt_ra_fill_chunk_ok_x86");
    emitter.instruction("call __rt_fread_direct");                              // raw read + attached filter; rax/rdx = filtered chunk
    emitter.instruction("mov QWORD PTR [rbp - 16], rax");                       // save the filtered chunk pointer
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the filtered chunk length
    abi::emit_load_symbol_to_reg(emitter, "rcx", RAW_COUNT_SYMBOL, 0);
    emitter.instruction("mov QWORD PTR [rbp - 48], rcx");                       // raw bytes the read consumed before filtering
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the fd: a PHP filter may have closed it
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "r10", "r9", "r11");
    emitter.instruction("mov r10, QWORD PTR [r9]");                             // current block of this fd
    emitter.instruction("mov QWORD PTR [rbp - 32], r10");                       // keep it for the copy
    emitter.instruction("test r10, r10");                                       // is the stream still buffered?
    emitter.instruction("jz __rt_ra_fill_gone_x86");                            // the stream was released during the filter call
    emitter.instruction(&format!("mov r11, QWORD PTR [r10 + {RA_RMARK}]"));     // raw mark before the read
    emitter.instruction("test r11, r11");                                       // was a position tracked?
    emitter.instruction("js __rt_ra_fill_marked_x86");                          // unseekable: nothing to advance
    emitter.instruction("add r11, QWORD PTR [rbp - 48]");                       // the raw mark follows the descriptor offset
    emitter.instruction(&format!("mov QWORD PTR [r10 + {RA_RMARK}], r11"));     // publish the advanced raw mark
    emitter.label("__rt_ra_fill_marked_x86");
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // filtered chunk length
    emitter.instruction("test rdx, rdx");                                       // did the read produce filtered bytes?
    emitter.instruction("jz __rt_ra_fill_empty_x86");                           // nothing to buffer from this read
    emitter.instruction(&format!("cmp QWORD PTR [r10 + {RA_CAP}], rdx"));       // does the chunk fit?
    emitter.instruction("jae __rt_ra_fill_have_x86");                           // reuse the block as is
    emitter.instruction("mov rdi, r10");                                        // realloc the existing block
    emitter.instruction(&format!("lea rsi, [rdx + {RA_DATA}]"));                // block size = header + chunk length
    emitter.instruction("call realloc");                                        // rax = grown block
    emitter.instruction("test rax, rax");                                       // did libc allocate?
    emitter.instruction("jz __rt_ra_fill_failed_x86");                          // libc refused: out-of-memory fatal
    emitter.instruction("mov rcx, QWORD PTR [rbp - 24]");                       // reload the chunk length
    emitter.instruction(&format!("mov QWORD PTR [rax + {RA_CAP}], rcx"));       // record the new data capacity
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the block across the table write
    emitter.instruction("mov r10, QWORD PTR [rbp - 8]");                        // reload the fd for the table write
    fd_tables::emit_fd_slot_grow_address(emitter, FdTable::ReadAhead, "r10", "r11");
    emitter.instruction("mov r10, QWORD PTR [rbp - 32]");                       // reload the block
    emitter.instruction("mov QWORD PTR [r11], r10");                            // publish the grown block for this fd
    emitter.label("__rt_ra_fill_have_x86");
    emitter.instruction(&format!("mov QWORD PTR [r10 + {RA_RD}], 0"));          // the read cursor restarts at the chunk start
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // reload the chunk length
    emitter.instruction(&format!("mov QWORD PTR [r10 + {RA_WR}], rdx"));        // the end cursor marks the chunk end
    emitter.instruction(&format!("add QWORD PTR [r10 + {RA_LEND}], rdx"));      // the new bytes extend the logical stream
    emitter.instruction(&format!("lea rdi, [r10 + {RA_DATA}]"));                // memcpy dest = block data
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // memcpy src = filtered chunk
    emitter.instruction("call memcpy");                                         // copy the filtered chunk into the block
    emitter.instruction("call __rt_ra_fill_drop_chunk_x86");                    // release the filtered chunk
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // return the buffered byte count
    emitter.instruction("jmp __rt_ra_fill_ret_x86");                            // common epilogue
    emitter.label("__rt_ra_fill_empty_x86");
    emitter.instruction("call __rt_ra_fill_drop_chunk_x86");                    // release the empty filtered chunk
    emitter.instruction("cmp QWORD PTR [rbp - 48], 0");                         // raw bytes behind the empty chunk?
    emitter.instruction("jne __rt_ra_fill_read_x86");                           // the filter swallowed real bytes: read on
    emitter.instruction("xor eax, eax");                                        // raw EOF or a would-block miss
    emitter.instruction("jmp __rt_ra_fill_ret_x86");                            // common epilogue
    emitter.label("__rt_ra_fill_gone_x86");
    emitter.instruction("call __rt_ra_fill_drop_chunk_x86");                    // release the chunk of the vanished stream
    emitter.instruction("xor eax, eax");                                        // nothing is buffered for a released stream
    emitter.label("__rt_ra_fill_ret_x86");
    emitter.instruction("add rsp, 48");                                         // release the slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return to the caller
    emitter.label("__rt_ra_fill_failed_x86");
    emitter.instruction("mov rax, QWORD PTR [rbp - 24]");                       // chunk length that could not be buffered
    emitter.instruction(&format!("add rax, {RA_DATA}"));                        // rax = the byte size realloc refused
    emitter.instruction("jmp __rt_heap_allocation_failed");                     // unconditional cross-atom branch to the out-of-memory fatal
    emitter.label("__rt_ra_fill_header_failed_x86");
    emitter.instruction(&format!("mov eax, {RA_DATA}"));                        // rax = the header size realloc refused
    emitter.instruction("jmp __rt_heap_allocation_failed");                     // unconditional cross-atom branch to the out-of-memory fatal
    // -- local subroutine: hand the chunk at [rbp - 16] back to the scratch/heap owner --
    emitter.label("__rt_ra_fill_drop_chunk_x86");
    emitter.instruction("sub rsp, 8");                                          // realign the stack for the nested calls
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // filtered chunk pointer from the caller frame
    emitter.instruction("test rax, rax");                                       // is there chunk storage to release?
    emitter.instruction("jz __rt_ra_fill_drop_done_x86");                       // no chunk storage to release
    emitter.instruction("xor edx, edx");                                        // release the whole chunk window
    emitter.instruction("call __rt_concat_publish");                            // hand the chunk's scratch window back
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // filtered chunk pointer
    emitter.instruction("call __rt_decref_any");                                // release a heap-backed or user-filter chunk
    emitter.label("__rt_ra_fill_drop_done_x86");
    emitter.instruction("add rsp, 8");                                          // undo the realignment
    emitter.instruction("ret");                                                 // back into the refill
}

/// `__rt_ra_lseek(rdi = fd, rsi = offset, rdx = whence) -> rax = new offset, or -1`.
/// See the AArch64 variant.
fn emit_lseek_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_lseek ---");
    emitter.label_global("__rt_ra_lseek");
    // Frame: [rbp-8] fd, [rbp-16] offset, [rbp-24] whence, [rbp-32] logical position / result.
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 32");                                         // aligned slots for the seek arguments
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the fd
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // save the requested offset
    emitter.instruction("mov QWORD PTR [rbp - 24], rdx");                       // save the requested whence
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdi", "r9", "r10");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("test r9, r9");                                         // was this fd ever buffered?
    emitter.instruction("jz __rt_ra_lseek_raw_x86");                            // never buffered: the raw offset is the logical one
    emitter.instruction("cmp rdx, 2");                                          // SEEK_SET, SEEK_CUR or SEEK_END?
    emitter.instruction("ja __rt_ra_lseek_fail_x86");                           // any other mode fails before the buffer or descriptor moves
    // -- SEEK_CUR forward inside the buffered bytes: skip them without asking the descriptor --
    emitter.instruction("cmp rdx, 1");                                          // SEEK_CUR?
    emitter.instruction("jne __rt_ra_lseek_not_cur_x86");                       // other seeks need the logical position
    emitter.instruction("cmp rsi, 1");                                          // a forward move?
    emitter.instruction("jl __rt_ra_lseek_not_cur_x86");                        // zero or backward moves reseek the descriptor
    emitter.instruction(&format!("mov r10, QWORD PTR [r9 + {RA_WR}]"));         // end cursor
    emitter.instruction(&format!("sub r10, QWORD PTR [r9 + {RA_RD}]"));         // buffered bytes still unread
    emitter.instruction("cmp rsi, r10");                                        // does the move stay inside the buffer?
    emitter.instruction("ja __rt_ra_lseek_not_cur_x86");                        // no: reseek the descriptor
    emitter.instruction(&format!("add QWORD PTR [r9 + {RA_RD}], rsi"));         // skip the buffered bytes
    emitter.instruction("xor eax, eax");                                        // success (works on pipes and sockets too)
    emitter.instruction("jmp __rt_ra_lseek_ret_x86");                           // the descriptor itself did not move
    emitter.label("__rt_ra_lseek_not_cur_x86");
    emitter.instruction("cmp rdx, 2");                                          // SEEK_END?
    emitter.instruction("je __rt_ra_lseek_raw_x86");                            // end-relative seeks need no logical rebasing
    emitter.instruction("xor esi, esi");                                        // offset 0 ...
    emitter.instruction("mov edx, 1");                                          // ... from SEEK_CUR: query the raw offset
    emitter.instruction("call lseek");                                          // rax = raw offset or -1
    emitter.instruction("test rax, rax");                                       // is the descriptor seekable?
    emitter.instruction("js __rt_ra_lseek_fail_x86");                           // unseekable: fail and keep the buffered bytes
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd
    emitter.instruction("mov rsi, rax");                                        // raw offset
    emitter.instruction("call __rt_ra_tell_adjust");                            // rax = logical position of the next unread byte
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the logical position
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // requested offset
    emitter.instruction("cmp QWORD PTR [rbp - 24], 1");                         // SEEK_CUR?
    emitter.instruction("jne __rt_ra_lseek_target_x86");                        // SEEK_SET offsets are already absolute
    emitter.instruction("add rsi, rax");                                        // SEEK_CUR is relative to the logical position
    emitter.label("__rt_ra_lseek_target_x86");
    emitter.instruction("mov QWORD PTR [rbp - 16], rsi");                       // absolute logical target
    emitter.instruction("mov QWORD PTR [rbp - 24], 0");                         // a raw seek, if needed, uses SEEK_SET
    // -- a forward seek inside the buffered bytes only advances the read cursor --
    emitter.instruction("mov rcx, rsi");                                        // target
    emitter.instruction("sub rcx, rax");                                        // distance from the logical position
    emitter.instruction("jle __rt_ra_lseek_raw_x86");                           // backward or zero moves reseek the descriptor
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdi", "r9", "r10");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // read-ahead block
    emitter.instruction(&format!("mov r10, QWORD PTR [r9 + {RA_WR}]"));         // end cursor
    emitter.instruction(&format!("sub r10, QWORD PTR [r9 + {RA_RD}]"));         // buffered bytes still unread
    emitter.instruction("cmp rcx, r10");                                        // does the target land inside the buffer?
    emitter.instruction("ja __rt_ra_lseek_raw_x86");                            // no: reseek the descriptor
    emitter.instruction(&format!("add QWORD PTR [r9 + {RA_RD}], rcx"));         // skip the buffered bytes up to the target
    emitter.instruction("mov rax, QWORD PTR [rbp - 16]");                       // return the logical target
    emitter.instruction("jmp __rt_ra_lseek_ret_x86");                           // the descriptor itself did not move
    emitter.label("__rt_ra_lseek_raw_x86");
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd
    emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // offset
    emitter.instruction("mov rdx, QWORD PTR [rbp - 24]");                       // whence
    emitter.instruction("call lseek");                                          // rax = new offset or -1
    emitter.instruction("test rax, rax");                                       // did the seek succeed?
    emitter.instruction("js __rt_ra_lseek_fail_x86");                           // failed: keep the buffered bytes
    emitter.instruction("mov QWORD PTR [rbp - 32], rax");                       // keep the new offset
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload the fd
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdi", "r9", "r10");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // read-ahead block
    emitter.instruction("mov rax, QWORD PTR [rbp - 32]");                       // new offset
    emitter.instruction("test r9, r9");                                         // was this fd ever buffered?
    emitter.instruction("jz __rt_ra_lseek_ret_x86");                            // never buffered
    emitter.instruction(&format!("mov QWORD PTR [r9 + {RA_RD}], 0"));           // drop the buffered bytes ...
    emitter.instruction(&format!("mov QWORD PTR [r9 + {RA_WR}], 0"));           // ... the descriptor moved
    emitter.instruction(&format!("mov QWORD PTR [r9 + {RA_LEND}], rax"));       // the logical position restarts here
    emitter.instruction(&format!("mov QWORD PTR [r9 + {RA_RMARK}], rax"));      // and so does the raw mark
    emitter.instruction("jmp __rt_ra_lseek_ret_x86");                           // return the new offset
    emitter.label("__rt_ra_lseek_fail_x86");
    emitter.instruction("mov rax, -1");                                         // report the failed seek
    emitter.label("__rt_ra_lseek_ret_x86");
    emitter.instruction("add rsp, 32");                                         // release the slots
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("ret");                                                 // return the new offset or -1
}

/// `__rt_ra_before_write(rdi = fd)`: see the AArch64 variant.
fn emit_before_write_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_before_write ---");
    emitter.label_global("__rt_ra_before_write");
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdi", "r9", "r10");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("test r9, r9");                                         // was this fd ever buffered?
    emitter.instruction("jz __rt_ra_before_write_none_x86");                    // the common unbuffered case returns at once
    emitter.instruction("push rbp");                                            // preserve the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the helper frame pointer
    emitter.instruction("sub rsp, 16");                                         // aligned slot for the fd
    emitter.instruction("mov QWORD PTR [rbp - 8], rdi");                        // save the fd
    emitter.instruction(&format!("mov r10, QWORD PTR [r9 + {RA_RD}]"));         // read cursor
    emitter.instruction(&format!("cmp r10, QWORD PTR [r9 + {RA_WR}]"));         // unread filtered bytes?
    emitter.instruction("jae __rt_ra_before_write_ret_x86");                    // drained: keep the block so ftell() stays logical
    emitter.instruction("xor esi, esi");                                        // offset 0 ...
    emitter.instruction("mov edx, 1");                                          // ... from SEEK_CUR: query the raw offset
    emitter.instruction("call lseek");                                          // rax = raw offset or -1
    emitter.instruction("test rax, rax");                                       // is the descriptor seekable?
    emitter.instruction("js __rt_ra_before_write_ret_x86");                     // unseekable: reads and writes are independent
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd
    emitter.instruction("mov rsi, rax");                                        // raw offset
    emitter.instruction("call __rt_ra_tell_adjust");                            // rax = logical position
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // seek the raw descriptor of this fd ...
    emitter.instruction("mov rsi, rax");                                        // ... to the logical position ...
    emitter.instruction("xor edx, edx");                                        // ... with SEEK_SET
    emitter.instruction("call lseek");                                          // put the raw offset where PHP code believes it is
    emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // fd
    emitter.instruction("call __rt_ra_release");                                // the write invalidates the buffered bytes
    emitter.label("__rt_ra_before_write_ret_x86");
    emitter.instruction("add rsp, 16");                                         // release the slot
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.label("__rt_ra_before_write_none_x86");
    emitter.instruction("ret");                                                 // return to the writer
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

/// `__rt_ra_tell_adjust(rdi = fd, rsi = raw position) -> rax = logical position`. Leaf.
fn emit_tell_adjust_x86_64(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: ra_tell_adjust ---");
    emitter.label_global("__rt_ra_tell_adjust");
    emitter.instruction("mov rax, rsi");                                        // default: the raw position is the logical one
    emitter.instruction("test rax, rax");                                       // did the raw query fail?
    emitter.instruction("js __rt_ra_tell_adjust_ret_x86");                      // a failed raw query stays a failure
    fd_tables::emit_fd_slot_address(emitter, FdTable::ReadAhead, "rdi", "r9", "r10");
    emitter.instruction("mov r9, QWORD PTR [r9]");                              // read-ahead block of this fd (0 = never buffered)
    emitter.instruction("test r9, r9");                                         // was this fd ever buffered?
    emitter.instruction("jz __rt_ra_tell_adjust_ret_x86");                      // nothing buffered
    emitter.instruction(&format!("mov r10, QWORD PTR [r9 + {RA_RMARK}]"));      // raw offset where the last refill ended
    emitter.instruction("test r10, r10");                                       // was a position tracked?
    emitter.instruction("js __rt_ra_tell_adjust_ret_x86");                      // no position was tracked
    emitter.instruction("sub rax, r10");                                        // raw bytes read past the buffer
    emitter.instruction(&format!("add rax, QWORD PTR [r9 + {RA_LEND}]"));       // logical position past those raw bytes
    emitter.instruction(&format!("mov r10, QWORD PTR [r9 + {RA_WR}]"));         // end cursor
    emitter.instruction(&format!("sub r10, QWORD PTR [r9 + {RA_RD}]"));         // filtered bytes still unread
    emitter.instruction("sub rax, r10");                                        // the next unread byte is that far back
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

    /// Returns every read-ahead helper emitted for `target` as one assembly listing.
    fn emit_for(target: Target) -> String {
        let mut emitter = Emitter::new(target);
        emit_read_ahead(&mut emitter);
        emitter.output()
    }

    /// Verifies each supported target emits the full read-ahead helper set, with refills
    /// reading through `__rt_fread_direct` rather than the `__rt_fread` dispatch.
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
                "__rt_ra_lseek",
                "__rt_ra_before_write",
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
