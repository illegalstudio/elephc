//! Purpose:
//! Owns the growable per-descriptor runtime tables (EOF flags, stream filters, TLS sessions,
//! popen/dir handles, ...) and the shared helpers every fd-indexed site uses to reach them.
//!
//! Called from:
//! - `crate::codegen_support::runtime::data` (descriptor data) and
//!   `crate::codegen_support::runtime::emitters` (`__rt_fd_slot_grow`, `__rt_fd_table_clear`).
//! - Runtime I/O emitters, stream-filter emitters, EIR I/O builtin lowerers and the web reset.
//!
//! Key details:
//! - Each table symbol names a 40-byte `.data` descriptor, not the entries:
//!   `[0] ptr`, `[8] capacity in fds`, `[16..32) zero entry`, `[32] entry stride in bytes`,
//!   optionally followed by an inline entry block (`FdTable::inline_capacity`, at `[40]`).
//!   `ptr` starts at that inline block (or NULL without one). The inline block is part of the
//!   runtime data, not libc memory: it is never passed to `realloc` or `free`. Once an fd
//!   outgrows the current capacity, `ptr` moves to libc `realloc` memory (process-lifetime
//!   metadata outside the PHP heap, like the GC candidate queue), zero-filled, with a
//!   power-of-two capacity.
//! - Reads never grow: an fd at or above the capacity (or negative, compared unsigned) resolves
//!   to the descriptor's zero entry, so it reads as "no EOF, no filter, no handle". Clearing
//!   writes use the same address; storing zero into the zero entry is harmless.
//! - Writes of a non-zero value first call `__rt_fd_slot_grow`, which reallocates to the next
//!   power of two above the fd. A failed `realloc` is the runtime's out-of-memory fatal
//!   (`__rt_heap_allocation_failed`, as for the GC candidate queue), so no caller can report
//!   success for state it did not record. Only descriptors that can never be real (negative,
//!   or at/above `USER_WRAPPER_FD_BASE`, the synthetic wrapper range) resolve to
//!   `_fd_slot_sink`, a scratch entry no read consults.

use crate::codegen_support::{abi, emit::Emitter, platform::Arch, platform::Platform, platform::Target};

/// Byte offset of the entry-block pointer inside a table descriptor.
pub(crate) const DESC_PTR: usize = 0;
/// Byte offset of the capacity (in descriptors) inside a table descriptor.
pub(crate) const DESC_CAP: usize = 8;
/// Byte offset of the 16-byte zero entry that out-of-range reads resolve to.
const DESC_ZERO: usize = 16;
/// Byte offset of the per-entry stride inside a table descriptor.
const DESC_STRIDE: usize = 32;
/// Byte offset of a table's inline entry block (right after the descriptor), when it has one.
const DESC_INLINE: usize = 40;
/// Smallest capacity a table grows to (keeps tiny fds from reallocating one by one).
const MIN_CAPACITY_MASK: u32 = 63;
/// Exclusive upper bound for a table index: synthetic user-wrapper/phar fds start here
/// (`USER_WRAPPER_FD_BASE`). Callers that must refuse such descriptors compare against it.
pub(crate) const MAX_FD: i64 = 0x4000_0000;
/// Scratch entry that absorbs writes the grow helper could not place.
const SINK: &str = "_fd_slot_sink";
/// Non-zero once `__rt_mark_standard_streams_once` has tagged fds 0-2.
const STD_STREAMS_MARKED: &str = "_std_streams_marked";
/// Runtime helper that tags fds 0-2 in `_php_wrapper_fds` the first time it runs.
pub(crate) const MARK_STANDARD_STREAMS_ONCE: &str = "__rt_mark_standard_streams_once";

/// One growable per-descriptor runtime table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FdTable {
    /// `feof()` state, one byte per fd.
    EofFlags,
    /// `popen()` `FILE*` per pipe descriptor.
    PopenFiles,
    /// `opendir()` `DIR*` per directory descriptor.
    DirHandles,
    /// `glob://` iterator state per synthetic directory descriptor.
    GlobHandles,
    /// Attached read-direction stream filter id, one byte per fd.
    ReadFilters,
    /// Attached write-direction stream filter id, one byte per fd.
    WriteFilters,
    /// `zlib.deflate` write-filter `z_stream*` per fd.
    ZstreamHandles,
    /// `bzip2.compress` write-filter `bz_stream*` per fd.
    BzstreamHandles,
    /// `convert.iconv.*` write-filter `iconv_t` per fd.
    IconvHandles,
    /// Apple-only `convert.iconv.*` write-filter option bits, one byte per fd.
    IconvWriteOptions,
    /// elephc-tls session handle per fd.
    TlsSessions,
    /// `stream_set_chunk_size()` value per fd.
    ChunkSize,
    /// `stream_socket_client()` host `(ptr, len)` pair per fd.
    ConnectHost,
    /// User-filter instances, `(read, write)` object pair per fd.
    UserFilterInstances,
    /// Descriptors opened through a `php://` fd wrapper (`php://stdin`, `php://fd/N`, ...),
    /// one byte per fd: PHP reads those like any non-plain stream, without the plain-file
    /// greedy `fread()` that sets EOF on a short read.
    PhpWrapperFds,
    /// `php://memory` / `php://temp` origin stamp read by `stream_get_meta_data()`, one byte
    /// per fd: bits 0-1 hold the kind (0 = ordinary descriptor, 1 = MEMORY, 2 = TEMP) and bits
    /// 2-3 PHP's normalized mode class (0 = "rb", 1 = "w+b", 2 = "a+b"). Written only by
    /// `__rt_fopen_php_url`; cleared by `__rt_fopen`, `__rt_tmpfile`, `fclose()`, the implicit
    /// scope-exit close and the php:// descriptor duplicates.
    StreamOrigin,
    /// Filtered read-ahead block per fd (libc memory; see `runtime::io::read_ahead`).
    ReadAhead,
    /// `fopen()` mode string as passed (at most 15 bytes, NUL-padded), 16 bytes per fd.
    StreamMode,
}

impl FdTable {
    /// Every table, in descriptor emission order.
    pub(crate) const ALL: [FdTable; 18] = [
        FdTable::EofFlags,
        FdTable::PopenFiles,
        FdTable::DirHandles,
        FdTable::GlobHandles,
        FdTable::ReadFilters,
        FdTable::WriteFilters,
        FdTable::ZstreamHandles,
        FdTable::BzstreamHandles,
        FdTable::IconvHandles,
        FdTable::IconvWriteOptions,
        FdTable::TlsSessions,
        FdTable::ChunkSize,
        FdTable::ConnectHost,
        FdTable::UserFilterInstances,
        FdTable::PhpWrapperFds,
        FdTable::StreamOrigin,
        FdTable::ReadAhead,
        FdTable::StreamMode,
    ];

    /// Returns the descriptor symbol of this table.
    pub(crate) fn symbol(self) -> &'static str {
        match self {
            FdTable::EofFlags => "_eof_flags",
            FdTable::PopenFiles => "_popen_files",
            FdTable::DirHandles => "_dir_handles",
            FdTable::GlobHandles => "_glob_handles",
            FdTable::ReadFilters => "_stream_read_filters",
            FdTable::WriteFilters => "_stream_write_filters",
            FdTable::ZstreamHandles => "_zstream_handles",
            FdTable::BzstreamHandles => "_bzstream_handles",
            FdTable::IconvHandles => "_iconv_handles",
            FdTable::IconvWriteOptions => "_iconv_write_options",
            FdTable::TlsSessions => "_tls_sessions",
            FdTable::ChunkSize => "_stream_chunk_size",
            FdTable::ConnectHost => "_stream_connect_host",
            FdTable::UserFilterInstances => "_user_filter_instances",
            FdTable::PhpWrapperFds => "_php_wrapper_fds",
            FdTable::StreamOrigin => "_stream_origin",
            FdTable::ReadAhead => "_stream_read_ahead",
            FdTable::StreamMode => "_stream_mode",
        }
    }

    /// Returns log2 of one fd's entry size in bytes.
    pub(crate) fn shift(self) -> u32 {
        match self {
            FdTable::EofFlags
            | FdTable::ReadFilters
            | FdTable::WriteFilters
            | FdTable::IconvWriteOptions
            | FdTable::PhpWrapperFds
            | FdTable::StreamOrigin => 0,
            FdTable::ConnectHost | FdTable::UserFilterInstances | FdTable::StreamMode => 4,
            _ => 3,
        }
    }

    /// Returns how many fds the table's inline entry block covers (0: no inline block).
    ///
    /// An inline block lives in the runtime data right after the descriptor, so writes below
    /// this capacity never call `realloc`. `_php_wrapper_fds` is written at every entry of a
    /// `--emit phpext` module, which resets its data per request: a heap block would be dropped
    /// (leaked) each request, while the inline block is reset with the rest of the data.
    /// `_stream_origin` and `_stream_mode` keep the same inline capacity, so the streams an
    /// extension request opens below fd 256 record their origin and mode without allocating.
    pub(crate) fn inline_capacity(self) -> u64 {
        match self {
            FdTable::PhpWrapperFds | FdTable::StreamOrigin | FdTable::StreamMode => 256,
            _ => 0,
        }
    }

    /// Reports whether this table exists on `target` (the iconv option bits are Apple-only).
    pub(crate) fn exists_on(self, target: Target) -> bool {
        self != FdTable::IconvWriteOptions || target.platform == Platform::MacOS
    }
}

/// Appends every table descriptor plus the write sink to the fixed runtime data section.
///
/// Descriptors live in `.data` because each carries its non-zero stride; the entry blocks are
/// allocated on first non-zero write, except a table with an inline block, whose descriptor
/// starts out pointing at the zeroed block that follows it.
pub(crate) fn emit_fd_table_data(out: &mut String, target: Target) {
    for table in FdTable::ALL {
        if !table.exists_on(target) {
            continue;
        }
        let symbol = table.symbol();
        let inline = table.inline_capacity();
        if inline == 0 {
            out.push_str(&format!(
                ".p2align 3\n.globl {symbol}\n{symbol}:\n    .quad 0\n    .quad 0\n    .quad 0\n    .quad 0\n    .quad {}\n",
                1u64 << table.shift()
            ));
        } else {
            out.push_str(&format!(
                ".p2align 3\n.globl {symbol}\n{symbol}:\n    .quad {symbol}+{DESC_INLINE}\n    .quad {inline}\n    .quad 0\n    .quad 0\n    .quad {}\n    .zero {}\n",
                1u64 << table.shift(),
                inline << table.shift()
            ));
        }
    }
    out.push_str(&crate::codegen_support::data_section::comm_directive(SINK, 16, target));
    out.push_str(&crate::codegen_support::data_section::comm_directive(STD_STREAMS_MARKED, 8, target));
}

/// Loads into `dest` the address of `table`'s entry for the fd in `fd`, never growing.
///
/// An fd outside the current capacity (negative fds compare as huge unsigned values) resolves
/// to the descriptor's zero entry, so loads read the "nothing attached" default and clearing
/// stores land harmlessly. Branch-free: one capacity compare selects the address. `fd`, `dest`
/// and `scratch` must be distinct 64-bit general registers; flags are clobbered.
pub(crate) fn emit_fd_slot_address(emitter: &mut Emitter, table: FdTable, fd: &str, dest: &str, scratch: &str) {
    let shift = table.shift();
    abi::emit_symbol_address(emitter, dest, table.symbol());
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldr {scratch}, [{dest}, #{DESC_CAP}]"));    // load the table capacity in descriptors
            emitter.instruction(&format!("cmp {fd}, {scratch}"));               // is the fd inside the allocated block (unsigned)?
            emitter.instruction(&format!("ldr {scratch}, [{dest}, #{DESC_PTR}]"));    // load the entry block base
            emitter.instruction(&format!("add {scratch}, {scratch}, {fd}, lsl #{shift}")); // address of this fd's entry inside the block
            emitter.instruction(&format!("add {dest}, {dest}, #{DESC_ZERO}"));  // address of the descriptor's zero entry
            emitter.instruction(&format!("csel {dest}, {scratch}, {dest}, lo"));     // in range: real entry; otherwise the zero entry
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {scratch}, {fd}"));               // copy the fd to scale it into a byte offset
            if shift != 0 {
                emitter.instruction(&format!("shl {scratch}, {shift}"));        // byte offset of this fd's entry
            }
            emitter.instruction(&format!("add {scratch}, QWORD PTR [{dest} + {DESC_PTR}]")); // address of this fd's entry inside the block
            emitter.instruction(&format!("cmp {fd}, QWORD PTR [{dest} + {DESC_CAP}]")); // is the fd inside the allocated block (unsigned)?
            emitter.instruction(&format!("lea {dest}, [{dest} + {DESC_ZERO}]"));      // address of the descriptor's zero entry
            emitter.instruction(&format!("cmovb {dest}, {scratch}"));           // in range: real entry; otherwise the zero entry
        }
    }
}

/// Per-descriptor state a raw `close()` must retire so a reused fd number starts clean:
/// attached read/write filter ids, EOF flag, chunk size, the recorded `fopen()` mode, and the
/// `php://` wrapper (non-greedy read) marker.
///
/// Clearing a filter id only stops the next descriptor from running that filter; the raw
/// close paths that use this list never ran a filter's flush or `onClose()` to begin with.
pub(crate) const CLOSE_RETIRED_TABLES: [FdTable; 6] = [
    FdTable::ReadFilters,
    FdTable::WriteFilters,
    FdTable::EofFlags,
    FdTable::ChunkSize,
    FdTable::StreamMode,
    FdTable::PhpWrapperFds,
];

/// Zeroes the whole entry of each table in `tables` for the fd in `fd`, never growing.
///
/// Entries past a table's capacity resolve to its zero entry, where the store is harmless.
/// `fd`, `base` and `scratch` must be distinct 64-bit general registers; `fd` is preserved,
/// `base`/`scratch` and the flags are clobbered.
pub(crate) fn emit_clear_fd_slots(emitter: &mut Emitter, tables: &[FdTable], fd: &str, base: &str, scratch: &str) {
    for &table in tables {
        emit_fd_slot_address(emitter, table, fd, base, scratch);
        let bytes = 1usize << table.shift();
        match emitter.target.arch {
            Arch::AArch64 => match bytes {
                1 => emitter.instruction(&format!("strb wzr, [{base}]")),       // retire this descriptor's one-byte entry
                8 => emitter.instruction(&format!("str xzr, [{base}]")),        // retire this descriptor's eight-byte entry
                _ => emitter.instruction(&format!("stp xzr, xzr, [{base}]")),   // retire this descriptor's sixteen-byte entry
            },
            Arch::X86_64 => match bytes {
                1 => emitter.instruction(&format!("mov BYTE PTR [{base}], 0")), // retire this descriptor's one-byte entry
                8 => emitter.instruction(&format!("mov QWORD PTR [{base}], 0")), // retire this descriptor's eight-byte entry
                _ => {
                    emitter.instruction(&format!("mov QWORD PTR [{base}], 0")); // retire the low half of this descriptor's entry
                    emitter.instruction(&format!("mov QWORD PTR [{base} + 8], 0")); // retire the high half of this descriptor's entry
                }
            },
        }
    }
}

/// Records a fixed `stream_get_meta_data()` mode (at most 8 bytes) for the fd in `fd`.
///
/// For streams PHP reports with a fixed mode whatever was asked (`tmpfile()` = `r+b`;
/// `php://memory`/`php://temp` use the `StreamOrigin` stamp instead). Grows the `StreamMode` table; a negative (failed)
/// fd lands in the write sink. `fd` is preserved; `dest`/`scratch` and the flags are clobbered.
pub(crate) fn emit_record_fd_mode_literal(emitter: &mut Emitter, mode: &str, fd: &str, dest: &str, scratch: &str) {
    assert!(!mode.is_empty() && mode.len() <= 8, "fixed stream modes fit in one quad");
    let mut value: u64 = 0;
    for (index, byte) in mode.bytes().enumerate() {
        value |= u64::from(byte) << (index * 8);
    }
    emit_fd_slot_grow_address(emitter, FdTable::StreamMode, fd, dest);
    abi::emit_load_int_immediate(emitter, scratch, value as i64);
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction(&format!("stp {scratch}, xzr, [{dest}]"));      // store the NUL-padded mode bytes into this fd's entry
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov QWORD PTR [{dest}], {scratch}")); // store the mode bytes into this fd's entry
            emitter.instruction(&format!("mov QWORD PTR [{dest} + 8], 0"));     // NUL-pad the rest of the entry
        }
    }
}

/// Loads into `dest` a writable address for `table`'s entry of the fd in `fd`, growing first.
///
/// Calls `__rt_fd_slot_grow`; every register other than `dest` is preserved (the sequence
/// saves the helper's argument registers and the link register itself) and the stack stays
/// 16-byte aligned. A synthetic or negative fd yields the shared sink entry. `fd` and
/// `dest` must be 64-bit general registers (they may be the same); flags are clobbered.
pub(crate) fn emit_fd_slot_grow_address(emitter: &mut Emitter, table: FdTable, fd: &str, dest: &str) {
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("sub sp, sp, #32");                             // spill area for the grow helper's argument registers
            emitter.instruction("stp x0, x1, [sp, #0]");                        // preserve the caller's x0/x1 across the helper call
            emitter.instruction("str x30, [sp, #16]");                          // preserve the caller's link register across bl
            if fd != "x1" {
                emitter.instruction(&format!("mov x1, {fd}"));                  // grow helper arg 1 = the descriptor number
            }
            abi::emit_symbol_address(emitter, "x0", table.symbol());
            emitter.instruction("bl __rt_fd_slot_grow");                        // x0 = writable entry address for this fd
            if dest != "x0" {
                emitter.instruction(&format!("mov {dest}, x0"));                // hand the entry address to the caller's register
            }
            emitter.instruction("ldr x30, [sp, #16]");                          // restore the caller's link register
            if dest != "x0" {
                emitter.instruction("ldr x0, [sp, #0]");                        // restore the caller's x0
            }
            if dest != "x1" {
                emitter.instruction("ldr x1, [sp, #8]");                        // restore the caller's x1
            }
            emitter.instruction("add sp, sp, #32");                             // release the spill area
        }
        Arch::X86_64 => {
            emitter.instruction("push rdi");                                    // preserve the caller's rdi across the helper call
            emitter.instruction("push rsi");                                    // preserve the caller's rsi across the helper call
            emitter.instruction("push rax");                                    // preserve the caller's rax across the helper call
            emitter.instruction("push rax");                                    // pad to an even push count to keep the call alignment
            if fd != "rsi" {
                emitter.instruction(&format!("mov rsi, {fd}"));                 // grow helper arg 1 = the descriptor number
            }
            abi::emit_symbol_address(emitter, "rdi", table.symbol());
            emitter.instruction("call __rt_fd_slot_grow");                      // rax = writable entry address for this fd
            if dest != "rax" {
                emitter.instruction(&format!("mov {dest}, rax"));               // hand the entry address to the caller's register
            }
            emitter.instruction("add rsp, 8");                                  // drop the alignment pad
            for reg in ["rax", "rsi", "rdi"] {
                if dest == reg {
                    emitter.instruction("add rsp, 8");                          // keep the entry address instead of the saved value
                } else {
                    emitter.instruction(&format!("pop {reg}"));                 // restore the caller's register
                }
            }
        }
    }
}

/// Marks fds 0, 1 and 2 in `_php_wrapper_fds` (inline, at process or request start).
///
/// PHP's `STDIN`/`STDOUT`/`STDERR` are `php://` streams, so a short `fread()` on them never
/// takes the greedy plain-file read even when they are redirected from a regular file. The
/// mark lives in the table rather than in an fd-number check so that a plain file that later
/// lands on fd 0-2 (after `fclose(STDIN)`, or in a process started with a closed stdio fd) is
/// greedy again once the close path clears the mark. Clobbers x9-x11 / r9, r11 and flags.
pub(crate) fn emit_mark_standard_streams(emitter: &mut Emitter) {
    for fd in 0..3 {
        match emitter.target.arch {
            Arch::AArch64 => {
                emitter.instruction(&format!("mov x11, #{fd}"));                // standard stream descriptor to mark
                emit_fd_slot_grow_address(emitter, FdTable::PhpWrapperFds, "x11", "x9");
                emitter.instruction("mov w10, #1");                             // php:// wrapper marker value
                emitter.instruction("strb w10, [x9]");                          // _php_wrapper_fds[fd] = 1
            }
            Arch::X86_64 => {
                emitter.instruction(&format!("mov r11, {fd}"));                 // standard stream descriptor to mark
                emit_fd_slot_grow_address(emitter, FdTable::PhpWrapperFds, "r11", "r9");
                emitter.instruction("mov BYTE PTR [r9], 1");                    // _php_wrapper_fds[fd] = 1
            }
        }
    }
}

/// Emits a call to `__rt_mark_standard_streams_once` (an ordinary call: it clobbers the
/// caller-saved registers, so entry points call it after spilling their incoming arguments).
pub(crate) fn emit_mark_standard_streams_once_call(emitter: &mut Emitter) {
    emitter.comment("STDIN/STDOUT/STDERR are php:// streams: no greedy plain-file fread()");
    abi::emit_call_label(emitter, MARK_STANDARD_STREAMS_ONCE);
}

/// Emits `__rt_mark_standard_streams_once`, which tags fds 0-2 in `_php_wrapper_fds` on its
/// first call and returns at once afterwards.
///
/// Every entry kind calls it before PHP code can run: the CLI and `--web` process entries,
/// `elephc_init()`, and each cdylib/staticlib/phpext export (a host may skip `elephc_init()`).
/// Running only once matters: a later call must not re-tag a plain file that PHP code opened
/// onto fd 0-2 after `fclose(STDIN)`. Clobbers caller-saved registers.
pub(crate) fn emit_mark_standard_streams_once(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mark_standard_streams_once ---");
    emitter.label_global(MARK_STANDARD_STREAMS_ONCE);
    match emitter.target.arch {
        Arch::AArch64 => {
            abi::emit_load_symbol_to_reg(emitter, "x9", STD_STREAMS_MARKED, 0);
            emitter.instruction("cbnz x9, __rt_mark_standard_streams_once_done");  // already tagged: never re-tag a reopened fd 0-2
            emitter.instruction("mov x9, #1");                                  // tagged-once marker value
            abi::emit_store_reg_to_symbol(emitter, "x9", STD_STREAMS_MARKED, 0);
            emit_mark_standard_streams(emitter);
            emitter.label("__rt_mark_standard_streams_once_done");
            emitter.instruction("ret");                                         // return to the entry point
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // realign the stack for the grow helper calls
            abi::emit_load_symbol_to_reg(emitter, "r9", STD_STREAMS_MARKED, 0);
            emitter.instruction("test r9, r9");                                 // have fds 0-2 been tagged already?
            emitter.instruction("jnz __rt_mark_standard_streams_once_done");    // already tagged: never re-tag a reopened fd 0-2
            emitter.instruction("mov r9, 1");                                   // tagged-once marker value
            abi::emit_store_reg_to_symbol(emitter, "r9", STD_STREAMS_MARKED, 0);
            emit_mark_standard_streams(emitter);
            emitter.label("__rt_mark_standard_streams_once_done");
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // return to the entry point
        }
    }
}

/// Emits `__rt_fd_slot_grow(desc, fd) -> entry address`.
///
/// AArch64: x0 = descriptor, x1 = fd, result in x0; x1 is clobbered, every other general and
/// SIMD register is preserved. x86_64: rdi = descriptor, rsi = fd, result in rax; rdi/rsi are
/// clobbered, everything else is preserved. An fd inside the capacity returns at once;
/// otherwise the block is reallocated to `max(64, next_pow2(fd + 1))` entries and the new tail
/// zero-filled; a table still on its inline block gets a fresh block with the inline entries
/// copied in (the inline block itself is never freed). Synthetic fds (>= `USER_WRAPPER_FD_BASE`, or negative) return `_fd_slot_sink`
/// and leave the table unchanged; a failed `realloc` ends in the out-of-memory fatal.
pub(crate) fn emit_fd_slot_grow(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fd_slot_grow ---");
    emitter.label_global("__rt_fd_slot_grow");
    match emitter.target.arch {
        Arch::AArch64 => emit_fd_slot_grow_aarch64(emitter),
        Arch::X86_64 => emit_fd_slot_grow_x86_64(emitter),
    }
}

/// Frame layout of the AArch64 grow slow path: saved x4..x17 after the frame record.
const ARM_SAVED_GPRS: [&str; 14] = [
    "x4", "x5", "x6", "x7", "x8", "x9", "x10", "x11", "x12", "x13", "x14", "x15", "x16", "x17",
];
/// AArch64 slow-path slot holding the descriptor address.
const ARM_DESC_SLOT: usize = 16 + 14 * 8;
/// AArch64 slow-path slot holding the requested fd.
const ARM_FD_SLOT: usize = ARM_DESC_SLOT + 8;
/// AArch64 slow-path slot holding the new capacity.
const ARM_CAP_SLOT: usize = ARM_FD_SLOT + 8;
/// AArch64 slow-path offset of the saved q0..q31 area (16-byte aligned).
const ARM_SIMD_BASE: usize = 160;
/// AArch64 slow-path frame size.
const ARM_FRAME: usize = ARM_SIMD_BASE + 32 * 16;

/// AArch64 body of `__rt_fd_slot_grow`.
fn emit_fd_slot_grow_aarch64(emitter: &mut Emitter) {
    emitter.instruction("stp x2, x3, [sp, #-16]!");                             // preserve the two scratch registers of the fast path
    emitter.instruction(&format!("ldr x2, [x0, #{DESC_CAP}]"));                 // load the current capacity in descriptors
    emitter.instruction("cmp x1, x2");                                          // is the fd already inside the block (unsigned)?
    emitter.instruction("b.hs __rt_fd_slot_grow_slow");                         // no: grow the block first
    emitter.label("__rt_fd_slot_grow_hit");
    emitter.instruction(&format!("ldr x2, [x0, #{DESC_STRIDE}]"));              // load the entry stride in bytes
    emitter.instruction("mul x1, x1, x2");                                      // byte offset of this fd's entry
    emitter.instruction(&format!("ldr x2, [x0, #{DESC_PTR}]"));                 // load the entry block base
    emitter.instruction("add x0, x2, x1");                                      // x0 = address of this fd's entry
    emitter.instruction("ldp x2, x3, [sp], #16");                               // restore the fast-path scratch registers
    emitter.instruction("ret");                                                 // return the entry address

    emitter.label("__rt_fd_slot_grow_slow");
    emitter.instruction(&format!("mov x2, #{MAX_FD}"));                         // first synthetic descriptor number
    emitter.instruction("cmp x1, x2");                                          // negative or synthetic fd (unsigned compare)?
    emitter.instruction("b.hs __rt_fd_slot_grow_sink");                         // such descriptors never get a table entry
    emitter.instruction(&format!("sub sp, sp, #{ARM_FRAME}"));                  // reserve the register-preserving frame
    emitter.instruction("stp x29, x30, [sp, #0]");                              // save the frame record
    emitter.instruction("mov x29, sp");                                         // establish the frame pointer
    for (index, pair) in ARM_SAVED_GPRS.chunks(2).enumerate() {
        let offset = 16 + index * 16;
        emitter.instruction(&format!("stp {}, {}, [sp, #{offset}]", pair[0], pair[1])); // preserve caller-visible scratch registers across libc
    }
    for index in 0..32 {
        let offset = ARM_SIMD_BASE + index * 16;
        emitter.instruction(&format!("str q{index}, [sp, #{offset}]"));         // preserve the SIMD register across libc
    }
    emitter.instruction(&format!("orr x2, x1, #{MIN_CAPACITY_MASK}"));          // fd | 63 so the capacity is at least 64
    emitter.instruction("clz x2, x2");                                          // leading zeros of the widened fd
    emitter.instruction("mov x3, #64");                                         // register width
    emitter.instruction("sub x2, x3, x2");                                      // bit length of the widened fd
    emitter.instruction("mov x3, #1");                                          // seed for the power of two
    emitter.instruction("lsl x3, x3, x2");                                      // new capacity = next power of two above the fd
    emitter.instruction(&format!("str x0, [sp, #{ARM_DESC_SLOT}]"));            // keep the descriptor across libc calls
    emitter.instruction(&format!("str x1, [sp, #{ARM_FD_SLOT}]"));              // keep the fd across libc calls
    emitter.instruction(&format!("str x3, [sp, #{ARM_CAP_SLOT}]"));             // keep the new capacity across libc calls
    emitter.instruction(&format!("ldr x2, [x0, #{DESC_STRIDE}]"));              // entry stride in bytes
    emitter.instruction("mul x1, x3, x2");                                      // realloc size = new capacity * stride
    emitter.instruction(&format!("add x4, x0, #{DESC_INLINE}"));                // address of an inline entry block, if the table has one
    emitter.instruction(&format!("ldr x0, [x0, #{DESC_PTR}]"));                 // realloc pointer = current block (NULL at first)
    emitter.instruction("cmp x0, x4");                                          // is the current block the inline one?
    emitter.instruction("csel x0, xzr, x0, eq");                                // inline blocks are not libc memory: allocate a fresh block
    emitter.bl_c("realloc");
    emitter.instruction("cbz x0, __rt_fd_slot_grow_failed");                    // libc could not grow the table: fatal, like other runtime metadata
    emitter.instruction(&format!("ldr x9, [sp, #{ARM_DESC_SLOT}]"));            // reload the descriptor
    emitter.instruction(&format!("ldr x10, [x9, #{DESC_PTR}]"));                // block the table used before growing
    emitter.instruction(&format!("add x1, x9, #{DESC_INLINE}"));                // memcpy source = the inline entry block
    emitter.instruction("cmp x10, x1");                                         // did the table still use its inline block?
    emitter.instruction("b.ne __rt_fd_slot_grow_publish");                      // no: realloc already carried the old entries
    emitter.instruction(&format!("ldr x10, [x9, #{DESC_CAP}]"));                // inline capacity in descriptors
    emitter.instruction(&format!("ldr x11, [x9, #{DESC_STRIDE}]"));             // entry stride in bytes
    emitter.instruction("mul x2, x10, x11");                                    // memcpy length = the inline entries
    emitter.bl_c("memcpy");                                                     // x0 = the new block, now holding the inline entries
    emitter.instruction(&format!("ldr x9, [sp, #{ARM_DESC_SLOT}]"));            // reload the descriptor
    emitter.label("__rt_fd_slot_grow_publish");
    emitter.instruction(&format!("str x0, [x9, #{DESC_PTR}]"));                 // publish the grown block
    emitter.instruction(&format!("ldr x10, [x9, #{DESC_CAP}]"));                // old capacity
    emitter.instruction(&format!("ldr x11, [x9, #{DESC_STRIDE}]"));             // entry stride in bytes
    emitter.instruction("mul x12, x10, x11");                                   // byte size of the already-initialized prefix
    emitter.instruction("add x0, x0, x12");                                     // memset dest = first new entry
    emitter.instruction(&format!("ldr x13, [sp, #{ARM_CAP_SLOT}]"));            // new capacity
    emitter.instruction("sub x2, x13, x10");                                    // number of new entries
    emitter.instruction("mul x2, x2, x11");                                     // memset length = new entries * stride
    emitter.instruction("mov w1, #0");                                          // memset fill byte
    emitter.bl_c("memset");
    emitter.instruction(&format!("ldr x9, [sp, #{ARM_DESC_SLOT}]"));            // reload the descriptor
    emitter.instruction(&format!("ldr x13, [sp, #{ARM_CAP_SLOT}]"));            // reload the new capacity
    emitter.instruction(&format!("str x13, [x9, #{DESC_CAP}]"));                // publish the new capacity once the tail is zeroed
    emitter.instruction(&format!("ldr x1, [sp, #{ARM_FD_SLOT}]"));              // reload the fd
    emitter.instruction("mov x0, x9");                                          // descriptor for the shared in-range path
    emitter.instruction("b __rt_fd_slot_grow_restore");                         // restore the preserved registers
    emitter.label("__rt_fd_slot_grow_failed");
    emitter.instruction(&format!("ldr x9, [sp, #{ARM_DESC_SLOT}]"));            // reload the descriptor for the fatal's request size
    emitter.instruction(&format!("ldr x10, [x9, #{DESC_STRIDE}]"));             // entry stride in bytes
    emitter.instruction(&format!("ldr x0, [sp, #{ARM_CAP_SLOT}]"));             // requested capacity in descriptors
    emitter.instruction("mul x0, x0, x10");                                     // x0 = the byte size realloc refused, reported by the fatal
    emitter.instruction("b __rt_heap_allocation_failed");                       // unconditional cross-atom branch to the shared out-of-memory fatal
    emitter.label("__rt_fd_slot_grow_restore");
    for (index, pair) in ARM_SAVED_GPRS.chunks(2).enumerate() {
        let offset = 16 + index * 16;
        emitter.instruction(&format!("ldp {}, {}, [sp, #{offset}]", pair[0], pair[1])); // restore caller-visible scratch registers
    }
    for index in 0..32 {
        let offset = ARM_SIMD_BASE + index * 16;
        emitter.instruction(&format!("ldr q{index}, [sp, #{offset}]"));         // restore the SIMD register
    }
    emitter.instruction("ldp x29, x30, [sp, #0]");                              // restore the frame record
    emitter.instruction(&format!("add sp, sp, #{ARM_FRAME}"));                  // release the register-preserving frame
    emitter.instruction("b __rt_fd_slot_grow_hit");                             // compute the entry inside the grown block
    emitter.label("__rt_fd_slot_grow_sink");
    abi::emit_symbol_address(emitter, "x0", SINK);
    emitter.instruction("ldp x2, x3, [sp], #16");                               // restore the fast-path scratch registers
    emitter.instruction("ret");                                                 // return the sink entry
}

/// x86_64 slow-path frame slots (below rbp): six saved GPRs, descriptor, fd, new capacity.
const X86_SAVED_GPRS: [&str; 6] = ["rcx", "rdx", "r8", "r9", "r10", "r11"];
/// x86_64 slow-path frame size after `push rbp` (16-byte multiple keeps calls aligned).
const X86_FRAME: usize = 80 + 16 * 16;
/// x86_64 slow-path slot holding the descriptor address.
const X86_DESC_SLOT: usize = 48;
/// x86_64 slow-path slot holding the requested fd.
const X86_FD_SLOT: usize = 56;
/// x86_64 slow-path slot holding the new capacity.
const X86_CAP_SLOT: usize = 64;
/// x86_64 slow-path offset of the saved xmm0..xmm15 area.
const X86_SIMD_BASE: usize = 80;

/// x86_64 body of `__rt_fd_slot_grow`.
fn emit_fd_slot_grow_x86_64(emitter: &mut Emitter) {
    emitter.instruction(&format!("cmp rsi, QWORD PTR [rdi + {DESC_CAP}]"));     // is the fd already inside the block (unsigned)?
    emitter.instruction("jae __rt_fd_slot_grow_slow");                          // no: grow the block first
    emitter.label("__rt_fd_slot_grow_hit");
    emitter.instruction("mov rax, rsi");                                        // fd to scale into a byte offset
    emitter.instruction(&format!("imul rax, QWORD PTR [rdi + {DESC_STRIDE}]")); // byte offset of this fd's entry
    emitter.instruction(&format!("add rax, QWORD PTR [rdi + {DESC_PTR}]"));     // rax = address of this fd's entry
    emitter.instruction("ret");                                                 // return the entry address

    emitter.label("__rt_fd_slot_grow_slow");
    emitter.instruction(&format!("cmp rsi, {MAX_FD}"));                         // negative or synthetic fd (unsigned compare)?
    emitter.instruction("jae __rt_fd_slot_grow_sink");                          // such descriptors never get a table entry
    emitter.instruction("push rbp");                                            // save the caller frame pointer
    emitter.instruction("mov rbp, rsp");                                        // establish the frame pointer
    emitter.instruction(&format!("sub rsp, {X86_FRAME}"));                      // reserve the register-preserving frame
    for (index, reg) in X86_SAVED_GPRS.iter().enumerate() {
        emitter.instruction(&format!("mov QWORD PTR [rsp + {}], {reg}", index * 8)); // preserve the caller-visible register across libc
    }
    for index in 0..16 {
        let offset = X86_SIMD_BASE + index * 16;
        emitter.instruction(&format!("movdqu XMMWORD PTR [rsp + {offset}], xmm{index}")); // preserve the SIMD register across libc
    }
    emitter.instruction(&format!("mov QWORD PTR [rsp + {X86_DESC_SLOT}], rdi")); // keep the descriptor across libc calls
    emitter.instruction(&format!("mov QWORD PTR [rsp + {X86_FD_SLOT}], rsi"));  // keep the fd across libc calls
    emitter.instruction("mov rax, rsi");                                        // widen the fd ...
    emitter.instruction(&format!("or rax, {MIN_CAPACITY_MASK}"));               // ... to at least 63 so the capacity is at least 64
    emitter.instruction("bsr rcx, rax");                                        // index of the highest set bit
    emitter.instruction("add ecx, 1");                                          // bit length of the widened fd
    emitter.instruction("mov eax, 1");                                          // seed for the power of two
    emitter.instruction("shl rax, cl");                                         // new capacity = next power of two above the fd
    emitter.instruction(&format!("mov QWORD PTR [rsp + {X86_CAP_SLOT}], rax")); // keep the new capacity across libc calls
    emitter.instruction(&format!("imul rax, QWORD PTR [rdi + {DESC_STRIDE}]")); // realloc size = new capacity * stride
    emitter.instruction("mov rsi, rax");                                        // realloc arg 1 = new byte size
    emitter.instruction(&format!("lea rcx, [rdi + {DESC_INLINE}]"));            // address of an inline entry block, if the table has one
    emitter.instruction(&format!("mov rdi, QWORD PTR [rdi + {DESC_PTR}]"));     // realloc arg 0 = current block (NULL at first)
    emitter.instruction("xor edx, edx");                                        // NULL block for the inline case
    emitter.instruction("cmp rdi, rcx");                                        // is the current block the inline one?
    emitter.instruction("cmove rdi, rdx");                                      // inline blocks are not libc memory: allocate a fresh block
    emitter.bl_c("realloc");
    emitter.instruction("test rax, rax");                                       // did realloc fail?
    emitter.instruction("jz __rt_fd_slot_grow_failed");                         // libc could not grow the table: fatal, like other runtime metadata
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {X86_DESC_SLOT}]")); // reload the descriptor
    emitter.instruction(&format!("lea rsi, [rcx + {DESC_INLINE}]"));            // memcpy source = the inline entry block
    emitter.instruction(&format!("cmp QWORD PTR [rcx + {DESC_PTR}], rsi"));     // did the table still use its inline block?
    emitter.instruction("jne __rt_fd_slot_grow_publish");                       // no: realloc already carried the old entries
    emitter.instruction(&format!("mov rdx, QWORD PTR [rcx + {DESC_CAP}]"));     // inline capacity in descriptors
    emitter.instruction(&format!("imul rdx, QWORD PTR [rcx + {DESC_STRIDE}]")); // memcpy length = the inline entries
    emitter.instruction("mov rdi, rax");                                        // memcpy dest = the new block
    emitter.bl_c("memcpy");                                                     // rax = the new block, now holding the inline entries
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {X86_DESC_SLOT}]")); // reload the descriptor
    emitter.label("__rt_fd_slot_grow_publish");
    emitter.instruction(&format!("mov QWORD PTR [rcx + {DESC_PTR}], rax"));     // publish the grown block
    emitter.instruction(&format!("mov rdx, QWORD PTR [rcx + {DESC_CAP}]"));     // old capacity
    emitter.instruction(&format!("mov r8, QWORD PTR [rcx + {DESC_STRIDE}]"));   // entry stride in bytes
    emitter.instruction("mov rdi, rdx");                                        // old capacity ...
    emitter.instruction("imul rdi, r8");                                        // ... times the stride = initialized prefix bytes
    emitter.instruction("add rdi, rax");                                        // memset dest = first new entry
    emitter.instruction(&format!("mov r9, QWORD PTR [rsp + {X86_CAP_SLOT}]"));  // new capacity
    emitter.instruction("sub r9, rdx");                                         // number of new entries
    emitter.instruction("imul r9, r8");                                         // memset length = new entries * stride
    emitter.instruction("mov rdx, r9");                                         // memset arg 2 = byte length
    emitter.instruction("xor esi, esi");                                        // memset fill byte
    emitter.bl_c("memset");
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {X86_DESC_SLOT}]")); // reload the descriptor
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {X86_CAP_SLOT}]")); // reload the new capacity
    emitter.instruction(&format!("mov QWORD PTR [rcx + {DESC_CAP}], rax"));     // publish the new capacity once the tail is zeroed
    emitter.instruction("jmp __rt_fd_slot_grow_restore");                       // restore the preserved registers
    emitter.label("__rt_fd_slot_grow_failed");
    emitter.instruction(&format!("mov rcx, QWORD PTR [rsp + {X86_DESC_SLOT}]")); // reload the descriptor for the fatal's request size
    emitter.instruction(&format!("mov rax, QWORD PTR [rsp + {X86_CAP_SLOT}]")); // requested capacity in descriptors
    emitter.instruction(&format!("imul rax, QWORD PTR [rcx + {DESC_STRIDE}]")); // rax = the byte size realloc refused, reported by the fatal
    emitter.instruction("jmp __rt_heap_allocation_failed");                     // unconditional cross-atom branch to the shared out-of-memory fatal
    emitter.label("__rt_fd_slot_grow_restore");
    for (index, reg) in X86_SAVED_GPRS.iter().enumerate() {
        emitter.instruction(&format!("mov {reg}, QWORD PTR [rsp + {}]", index * 8)); // restore the caller-visible register
    }
    for index in 0..16 {
        let offset = X86_SIMD_BASE + index * 16;
        emitter.instruction(&format!("movdqu xmm{index}, XMMWORD PTR [rsp + {offset}]")); // restore the SIMD register
    }
    emitter.instruction(&format!("mov rdi, QWORD PTR [rsp + {X86_DESC_SLOT}]")); // reload the descriptor for the entry address
    emitter.instruction(&format!("mov rsi, QWORD PTR [rsp + {X86_FD_SLOT}]"));  // reload the fd for the entry address
    emitter.instruction("mov rsp, rbp");                                        // release the register-preserving frame
    emitter.instruction("pop rbp");                                             // restore the caller frame pointer
    emitter.instruction("jmp __rt_fd_slot_grow_hit");                           // compute the entry inside the grown block
    emitter.label("__rt_fd_slot_grow_sink");
    abi::emit_symbol_address(emitter, "rax", SINK);
    emitter.instruction("ret");                                                 // return the sink entry
}

/// Emits `__rt_fd_table_clear(desc)`: zero-fills a table's allocated entries, keeping the block.
///
/// Used by the `--web` request reset. AArch64 takes x0, x86_64 rdi; caller-saved registers are
/// clobbered like any libc call. A never-grown table (capacity 0) returns at once.
pub(crate) fn emit_fd_table_clear(emitter: &mut Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fd_table_clear ---");
    emitter.label_global("__rt_fd_table_clear");
    match emitter.target.arch {
        Arch::AArch64 => {
            emitter.instruction("stp x29, x30, [sp, #-16]!");                   // save the frame record for the memset call
            emitter.instruction("mov x29, sp");                                 // establish the frame pointer
            emitter.instruction(&format!("ldr x1, [x0, #{DESC_CAP}]"));         // capacity in descriptors
            emitter.instruction("cbz x1, __rt_fd_table_clear_done");            // nothing allocated yet
            emitter.instruction(&format!("ldr x2, [x0, #{DESC_STRIDE}]"));      // entry stride in bytes
            emitter.instruction("mul x2, x1, x2");                              // memset length = capacity * stride
            emitter.instruction(&format!("ldr x0, [x0, #{DESC_PTR}]"));         // memset dest = entry block
            emitter.instruction("mov w1, #0");                                  // memset fill byte
            emitter.bl_c("memset");
            emitter.label("__rt_fd_table_clear_done");
            emitter.instruction("ldp x29, x30, [sp], #16");                     // restore the frame record
            emitter.instruction("ret");                                         // return to the web reset
        }
        Arch::X86_64 => {
            emitter.instruction("push rbp");                                    // save the caller frame pointer (aligns the call)
            emitter.instruction("mov rbp, rsp");                                // establish the frame pointer
            emitter.instruction(&format!("mov rdx, QWORD PTR [rdi + {DESC_CAP}]")); // capacity in descriptors
            emitter.instruction("test rdx, rdx");                               // has the table ever grown?
            emitter.instruction("jz __rt_fd_table_clear_done");                 // nothing allocated yet
            emitter.instruction(&format!("imul rdx, QWORD PTR [rdi + {DESC_STRIDE}]")); // memset length = capacity * stride
            emitter.instruction(&format!("mov rdi, QWORD PTR [rdi + {DESC_PTR}]")); // memset dest = entry block
            emitter.instruction("xor esi, esi");                                // memset fill byte
            emitter.bl_c("memset");
            emitter.label("__rt_fd_table_clear_done");
            emitter.instruction("pop rbp");                                     // restore the caller frame pointer
            emitter.instruction("ret");                                         // return to the web reset
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::codegen_support::platform::Arch;

    /// `_php_wrapper_fds` starts on its inline block (so marking fds 0-2 at every phpext entry
    /// never reallocates), while the other tables start empty and allocate on first write.
    #[test]
    fn php_wrapper_table_starts_on_its_inline_block() {
        for target in [Target::new(Platform::MacOS, Arch::AArch64), Target::new(Platform::Linux, Arch::X86_64)] {
            let mut out = String::new();
            emit_fd_table_data(&mut out, target);
            assert!(out.contains("_php_wrapper_fds:\n    .quad _php_wrapper_fds+40\n    .quad 256\n    .quad 0\n    .quad 0\n    .quad 1\n    .zero 256\n"), "{out}");
            assert!(out.contains("_eof_flags:\n    .quad 0\n    .quad 0\n"), "{out}");
        }
    }

    /// `_stream_mode` starts on an inline block of 256 sixteen-byte entries, so recording a mode
    /// never allocates a block that a phpext request reset would drop.
    #[test]
    fn stream_mode_table_starts_on_its_inline_block() {
        for target in [Target::new(Platform::MacOS, Arch::AArch64), Target::new(Platform::Linux, Arch::X86_64)] {
            let mut out = String::new();
            emit_fd_table_data(&mut out, target);
            assert!(out.contains("_stream_mode:\n    .quad _stream_mode+40\n    .quad 256\n    .quad 0\n    .quad 0\n    .quad 16\n    .zero 4096\n"), "{out}");
        }
    }
}
