//! Purpose:
//! Owns the growable per-descriptor runtime tables (EOF flags, stream filters, TLS sessions,
//! popen/dir handles, ...) and the shared helpers every fd-indexed site uses to reach them.
//!
//! Called from:
//! - Compiler runtime data and helper emission under `src/codegen_support/runtime`
//!   (`__rt_fd_slot_grow`, `__rt_fd_table_clear`).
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

use crate::{abi, Arch, Emitter, data::DataTarget};

/// Byte offset of the entry-block pointer inside a table descriptor.
const DESC_PTR: usize = 0;
/// Byte offset of the capacity (in descriptors) inside a table descriptor.
const DESC_CAP: usize = 8;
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
pub const MAX_FD: i64 = 0x4000_0000;
/// Scratch entry that absorbs writes the grow helper could not place.
const SINK: &str = "_fd_slot_sink";
/// Non-zero once `__rt_mark_standard_streams_once` has tagged fds 0-2.
const STD_STREAMS_MARKED: &str = "_std_streams_marked";
/// Runtime helper that tags fds 0-2 in `_php_wrapper_fds` the first time it runs.
pub const MARK_STANDARD_STREAMS_ONCE: &str = "__rt_mark_standard_streams_once";

/// One growable per-descriptor runtime table.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FdTable {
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
    /// Per-descriptor stream origin and normalized PHP mode class, packed into one byte.
    StreamOrigin,
}

impl FdTable {
    /// Every table, in descriptor emission order.
    const ALL: [FdTable; 16] = [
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
    ];

    /// Returns the descriptor symbol of this table.
    const fn symbol(self) -> &'static str {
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
        }
    }

    /// Returns log2 of one fd's entry size in bytes.
    const fn shift(self) -> u32 {
        match self {
            FdTable::EofFlags
            | FdTable::ReadFilters
            | FdTable::WriteFilters
            | FdTable::IconvWriteOptions
            | FdTable::PhpWrapperFds
            | FdTable::StreamOrigin => 0,
            FdTable::ConnectHost | FdTable::UserFilterInstances => 4,
            _ => 3,
        }
    }

    /// Returns how many fds the table's inline entry block covers (0: no inline block).
    ///
    /// An inline block lives in the runtime data right after the descriptor, so writes below
    /// this capacity never call `realloc`. `_php_wrapper_fds` is written at every entry of a
    /// `--emit phpext` module, which resets its data per request: a heap block would be dropped
    /// (leaked) each request, while the inline block is reset with the rest of the data.
    const fn inline_capacity(self) -> u64 {
        match self {
            FdTable::PhpWrapperFds | FdTable::StreamOrigin => 256,
            _ => 0,
        }
    }

    /// Reports whether this table exists when Apple-only iconv options are available.
    const fn exists_with_iconv_options(self, include_iconv_options: bool) -> bool {
        match self {
            FdTable::IconvWriteOptions => include_iconv_options,
            _ => true,
        }
    }
}

/// Returns how many growable fd tables are emitted for this target configuration.
pub fn emitted_table_count(include_iconv_options: bool) -> usize {
    FdTable::ALL
        .iter()
        .filter(|table| table.exists_with_iconv_options(include_iconv_options))
        .count()
}

/// Appends every table descriptor plus the write sink to the fixed runtime data section.
///
/// Descriptors live in `.data` because each carries its non-zero stride; the entry blocks are
/// allocated on first non-zero write, except a table with an inline block, whose descriptor
/// starts out pointing at the zeroed block that follows it.
pub fn emit_fd_table_data(
    out: &mut String,
    target: &impl DataTarget,
    include_iconv_options: bool,
) {
    for table in FdTable::ALL {
        if !table.exists_with_iconv_options(include_iconv_options) {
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
    out.push_str(&target.common(SINK, 16));
    out.push_str(&target.common(STD_STREAMS_MARKED, 8));
}

/// Loads into `dest` the address of `table`'s entry for the fd in `fd`, never growing.
///
/// An fd outside the current capacity (negative fds compare as huge unsigned values) resolves
/// to the descriptor's zero entry, so loads read the "nothing attached" default and clearing
/// stores land harmlessly. Branch-free: one capacity compare selects the address. `fd`, `dest`
/// and `scratch` must be distinct 64-bit general registers; flags are clobbered.
fn emit_fd_slot_address(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    dest: &str,
    scratch: &str,
) {
    let shift = table.shift();
    abi::emit_symbol_address(emitter, dest, table.symbol());
    match emitter.arch() {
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

/// Loads into `dest` a writable address for `table`'s entry of the fd in `fd`, growing first.
///
/// Calls `__rt_fd_slot_grow`; every register other than `dest` is preserved (the sequence
/// saves the helper's argument registers and the link register itself) and the stack stays
/// 16-byte aligned. A synthetic or negative fd yields the shared sink entry. `fd` and
/// `dest` must be 64-bit general registers (they may be the same); flags are clobbered.
fn emit_fd_slot_grow_address(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    dest: &str,
) {
    match emitter.arch() {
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

/// Loads one scalar byte from an fd-indexed table without growing it.
///
/// `fd`, `address` and `scratch` must be distinct registers. The destination may reuse any of
/// them because the byte load consumes the selected address before overwriting its destination.
pub fn emit_load_fd_byte(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    destination: &str,
    address: &str,
    scratch: &str,
) {
    assert_byte_table(table);
    emit_fd_slot_address(emitter, table, fd, address, scratch);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!(
            "ldrb {destination}, [{address}]"
        )),                                                                     // load the selected scalar byte
        Arch::X86_64 => emitter.instruction(&format!(
            "movzx {destination}, BYTE PTR [{address}]"
        )),                                                                     // load and widen the selected scalar byte
    }
}

/// Publishes one scalar byte in an fd-indexed table, growing it first.
///
/// The byte-width `source` register and `address` must be distinct. The grow helper preserves
/// the source register.
pub fn emit_publish_fd_byte(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    source: &str,
    address: &str,
) {
    assert_byte_table(table);
    emit_fd_slot_grow_address(emitter, table, fd, address);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!(
            "strb {source}, [{address}]"
        )),                                                                     // publish the selected scalar byte
        Arch::X86_64 => emitter.instruction(&format!(
            "mov BYTE PTR [{address}], {source}"
        )),                                                                     // publish the selected scalar byte
    }
}

/// Publishes one immediate scalar byte in an fd-indexed table, growing it first.
///
/// `arm_value` is a caller-selected 32-bit AArch64 scratch register distinct from `address`.
/// x86_64 stores the immediate directly and does not inspect that argument.
pub fn emit_publish_fd_byte_immediate(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    value: u8,
    address: &str,
    arm_value: &str,
) {
    assert_byte_table(table);
    emit_fd_slot_grow_address(emitter, table, fd, address);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("mov {arm_value}, #{value}"));         // materialize the immediate scalar byte
            emitter.instruction(&format!("strb {arm_value}, [{address}]"));     // publish the immediate scalar byte
        }
        Arch::X86_64 => emitter.instruction(&format!(
            "mov BYTE PTR [{address}], {value}"
        )),                                                                     // publish the immediate scalar byte
    }
}

/// Clears one scalar byte in an fd-indexed table without growing it.
///
/// `fd`, `address` and `scratch` must be distinct registers.
pub fn emit_clear_fd_byte(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    address: &str,
    scratch: &str,
) {
    assert_byte_table(table);
    emit_fd_slot_address(emitter, table, fd, address, scratch);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!(
            "strb wzr, [{address}]"
        )),                                                                     // clear the selected scalar byte
        Arch::X86_64 => emitter.instruction(&format!(
            "mov BYTE PTR [{address}], 0"
        )),                                                                     // clear the selected scalar byte
    }
}

/// Rejects word and pair tables passed to the scalar-byte accessors.
fn assert_byte_table(table: FdTable) {
    assert_eq!(table.shift(), 0, "fd scalar-byte table must use one-byte entries");
}

/// Loads one borrowed opaque word from an fd-indexed owner table.
///
/// `fd`, `address` and `scratch` must be distinct registers. `destination` may reuse `fd` or
/// `scratch` because the entry address is complete before the load, but not `address`.
pub fn emit_load_fd_word(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    destination: &str,
    address: &str,
    scratch: &str,
) {
    assert_word_table(table);
    emit_fd_slot_address(emitter, table, fd, address, scratch);
    emitter.emit_load_from_address(destination, address, 0);
}

/// Publishes one opaque word into an fd-indexed owner table, growing it first.
///
/// `address` must differ from `fd` and `source`; the grow helper preserves `source`.
pub fn emit_publish_fd_word(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    source: &str,
    address: &str,
) {
    assert_word_table(table);
    emit_fd_slot_grow_address(emitter, table, fd, address);
    emitter.emit_store_to_address(source, address, 0);
}

/// Reserves an fd-indexed word before constructing an owner that will be published there.
///
/// This moves a possible metadata allocation failure before the foreign owner exists. The
/// subsequent `emit_publish_fd_word` will find the slot already within capacity.
pub fn emit_reserve_fd_word(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    address: &str,
) {
    assert_word_table(table);
    emit_fd_slot_grow_address(emitter, table, fd, address);
}

/// Reserves an fd-indexed byte before constructing a native owner that also needs it.
pub fn emit_reserve_fd_byte(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    address: &str,
) {
    assert_byte_table(table);
    emit_fd_slot_grow_address(emitter, table, fd, address);
}

/// Clears one opaque word in an fd-indexed owner table without growing it.
///
/// `fd`, `address` and `scratch` must be distinct registers.
pub fn emit_clear_fd_word(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    address: &str,
    scratch: &str,
) {
    assert_word_table(table);
    emit_fd_slot_address(emitter, table, fd, address, scratch);
    emitter.emit_store_zero_to_address(address, 0);
}

/// Detaches one opaque word from an fd-indexed owner table.
///
/// The entry is cleared before the caller can release or otherwise consume the returned owner.
/// `fd`, `address` and `scratch` must be distinct registers. `destination` may reuse `fd` or
/// `scratch` because the entry address is complete before the load, but not `address`.
pub fn emit_take_fd_word(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    destination: &str,
    address: &str,
    scratch: &str,
) {
    emit_load_fd_word(emitter, table, fd, destination, address, scratch);
    emitter.emit_store_zero_to_address(address, 0);
}

/// Replaces one fd-indexed word and returns the previous value without a second lookup.
///
/// The replacement is preserved by the grow helper. `address` must differ from `fd`,
/// `replacement` and `previous`.
pub fn emit_replace_fd_word(
    emitter: &mut impl Emitter,
    table: FdTable,
    fd: &str,
    replacement: &str,
    previous: &str,
    address: &str,
) {
    assert_word_table(table);
    emit_fd_slot_grow_address(emitter, table, fd, address);
    emitter.emit_load_from_address(previous, address, 0);
    emitter.emit_store_to_address(replacement, address, 0);
}

/// Rejects byte and pair tables passed to the opaque-word accessors.
fn assert_word_table(table: FdTable) { assert_eq!(table.shift(), 3, "fd owner table must use one-word entries"); }

/// One owning direction inside an fd's user-filter instance pair.
#[derive(Clone, Copy)]
pub enum UserFilterDirection {
    /// Read-side filter instance.
    Read,
    /// Write-side filter instance.
    Write,
}

impl UserFilterDirection {
    /// Returns this direction's byte offset inside the pair.
    const fn offset(self) -> usize {
        match self {
            Self::Read => 0,
            Self::Write => 8,
        }
    }
}

/// Publishes one independently owned user-filter instance for an fd direction.
pub fn emit_publish_user_filter_instance(
    emitter: &mut impl Emitter,
    fd: &str,
    direction: UserFilterDirection,
    source: &str,
    address: &str,
) {
    emit_fd_slot_grow_address(emitter, FdTable::UserFilterInstances, fd, address);
    emitter.emit_store_to_address(source, address, direction.offset());
}

/// Reserves an fd's owner pair before the new filter receiver loses its unwind guard.
pub fn emit_reserve_user_filter_instance(emitter: &mut impl Emitter, fd: &str, address: &str) {
    emit_fd_slot_grow_address(emitter, FdTable::UserFilterInstances, fd, address);
}

/// Addresses one fd's adjacent read/write user-filter owner pair without growing it.
fn emit_user_filter_instance_pair_address(
    emitter: &mut impl Emitter,
    fd: &str,
    address: &str,
    scratch: &str,
) {
    emit_fd_slot_address(emitter, FdTable::UserFilterInstances, fd, address, scratch);
}

/// Loads the user-filter instance selected by a runtime direction index (0 read, 1 write).
pub fn emit_load_user_filter_instance(
    emitter: &mut impl Emitter,
    fd: &str,
    direction: &str,
    destination: &str,
    address: &str,
    scratch: &str,
) {
    emit_user_filter_instance_pair_address(emitter, fd, address, scratch);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!(
            "ldr {destination}, [{address}, {direction}, lsl #3]"
        )),                                                                     // load the selected directional owner
        Arch::X86_64 => emitter.instruction(&format!(
            "mov {destination}, QWORD PTR [{address} + {direction} * 8]"
        )),                                                                     // load the selected directional owner
    }
}

/// Loads and combines the presence of both user-filter instance owners for one fd.
pub fn emit_load_user_filter_instance_pair_presence(
    emitter: &mut impl Emitter,
    fd: &str,
    destination: &str,
    second: &str,
    address: &str,
    scratch: &str,
) {
    emit_user_filter_instance_pair_address(emitter, fd, address, scratch);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("ldp {destination}, {second}, [{address}]")); // load both directional owners
            emitter.instruction(&format!("orr {destination}, {destination}, {second}")); // combine their presence into one predicate
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {destination}, QWORD PTR [{address}]")); // load the read-direction owner
            emitter.instruction(&format!("or {destination}, QWORD PTR [{address} + 8]")); // combine the write-direction owner presence
        }
    }
}

/// Detaches the selected user-filter instance owners and stores them in the caller's frame.
///
/// A zero `selected` value detaches both directions. Otherwise only directions whose owner
/// equals `selected` are detached. The associated byte filter id is cleared with the owner so
/// descriptor reuse cannot observe half-retired state. The caller owns the detached objects in
/// `owners_frame_offset` and `owners_frame_offset + 8` after this transaction returns.
pub fn emit_detach_user_filter_instances(
    emitter: &mut impl Emitter,
    fd: &str,
    selected: &str,
    frame: &str,
    fd_frame_offset: usize,
    owners_frame_offset: usize,
) {
    let (result, pair, index, filter_fd, filter_address) = match emitter.arch() {
        Arch::AArch64 => ("x0", "x9", "x10", "x12", "x11"),
        Arch::X86_64 => ("rax", "r9", "r10", "r8", "r11"),
    };
    emit_user_filter_instance_pair_address(emitter, fd, pair, index);
    for direction in 0usize..2 {
        let detach = format!("__rt_user_filter_detach_{direction}");
        let saved = format!("__rt_user_filter_saved_{direction}");
        emitter.emit_load_int_immediate(index, direction as i64);
        crate::guarded_owners::emit_load_indexed_owner(emitter, pair, index, result);
        emitter.instruction(&match emitter.arch() {
            Arch::AArch64 => format!("cmp {selected}, #0"),
            Arch::X86_64 => format!("test {selected}, {selected}"),
        });                                                                     // zero selects the ordinary close of every direction
        emitter.instruction(&format!(
            "{} {detach}",
            match emitter.arch() {
                Arch::AArch64 => "b.eq",
                Arch::X86_64 => "jz",
            }
        ));                                                                     // a full close has no object selection filter
        emitter.instruction(&format!("cmp {result}, {selected}"));              // a refused attach owns only matching provisional roots
        emitter.instruction(&format!(
            "{} {detach}",
            match emitter.arch() {
                Arch::AArch64 => "b.eq",
                Arch::X86_64 => "je",
            }
        ));                                                                     // preserve unrelated direction instances
        emitter.emit_load_int_immediate(result, 0);
        emitter.emit_jump(&saved);
        emitter.label(&detach);
        crate::guarded_owners::emit_clear_indexed_owner(emitter, pair, index);
        emitter.instruction(match emitter.arch() {
            Arch::AArch64 => "cmp x0, #0",
            Arch::X86_64 => "test rax, rax",
        });                                                                     // preserve builtin filter IDs in slots without user objects
        emitter.instruction(&format!(
            "{} {saved}",
            match emitter.arch() {
                Arch::AArch64 => "b.eq",
                Arch::X86_64 => "jz",
            }
        ));                                                                     // empty user slots have no filter ID to retire
        emitter.emit_load_from_address(filter_fd, frame, fd_frame_offset);
        emit_clear_fd_byte(
            emitter,
            if direction == 0 { FdTable::ReadFilters } else { FdTable::WriteFilters },
            filter_fd,
            filter_address,
            index,
        );
        emitter.label(&saved);
        emitter.emit_store_to_address(result, frame, owners_frame_offset + direction * 8);
    }
}

/// Publishes the independently persisted `(pointer, length)` connection host for one fd.
pub fn emit_publish_connect_host(
    emitter: &mut impl Emitter,
    fd: &str,
    pointer: &str,
    length: &str,
    address: &str,
) {
    emit_fd_slot_grow_address(emitter, FdTable::ConnectHost, fd, address);
    emitter.emit_store_to_address(pointer, address, 0);
    emitter.emit_store_to_address(length, address, 8);
}

/// Reserves the connection-host pair before persisting bytes for a newly opened socket.
pub fn emit_reserve_connect_host(emitter: &mut impl Emitter, fd: &str, address: &str) {
    emit_fd_slot_grow_address(emitter, FdTable::ConnectHost, fd, address);
}

/// Loads the borrowed `(pointer, length)` connection host pair for one fd.
pub fn emit_load_connect_host(
    emitter: &mut impl Emitter,
    fd: &str,
    pointer: &str,
    length: &str,
    address: &str,
    scratch: &str,
) {
    emit_fd_slot_address(emitter, FdTable::ConnectHost, fd, address, scratch);
    emitter.emit_load_from_address(pointer, address, 0);
    emitter.emit_load_from_address(length, address, 8);
}

/// Clears the read and write filter identifiers attached to `fd`.
///
/// The caller owns any filter-instance retirement that must run before these physical slots
/// are forgotten. `fd` must not be x9/x10 on AArch64 or r9/r10 on x86_64.
pub fn emit_clear_fd_filter_state(emitter: &mut impl Emitter, fd: &str) {
    emit_clear_fd_tables(emitter, fd, &[FdTable::ReadFilters, FdTable::WriteFilters]);
}

/// Clears every scalar table entry that must not survive reuse of a closed descriptor.
///
/// Owner-bearing tables are retired separately: this helper clears the filter identifiers,
/// EOF marker, configured chunk size and php-wrapper marker only. `fd` must not be x9/x10 on
/// AArch64 or r9/r10 on x86_64.
pub fn emit_clear_closed_fd_state(emitter: &mut impl Emitter, fd: &str) {
    emit_clear_fd_tables(
        emitter,
        fd,
        &[
            FdTable::ReadFilters,
            FdTable::WriteFilters,
            FdTable::EofFlags,
            FdTable::ChunkSize,
            FdTable::PhpWrapperFds,
        ],
    );
}

/// Clears non-filter scalar state when `pclose()` retires a pipe descriptor.
///
/// Filter identifiers remain intact because the process-pipe path does not own user-filter
/// lifecycle callbacks. `fd` must not be x9/x10 on AArch64 or r9/r10 on x86_64.
pub fn emit_clear_pclosed_fd_state(emitter: &mut impl Emitter, fd: &str) {
    emit_clear_fd_tables(
        emitter,
        fd,
        &[FdTable::EofFlags, FdTable::ChunkSize, FdTable::PhpWrapperFds],
    );
}

/// Detaches and releases the independently persisted connection host for `fd`.
///
/// The table entry is cleared before the heap release can reenter. The descriptor is restored
/// to the target integer-result register after the release. `fd` must be that result register.
pub fn emit_retire_fd_connect_host(emitter: &mut impl Emitter, fd: &str) {
    let arm = emitter.arch() == Arch::AArch64;
    let (base, scratch) = if arm { ("x9", "x10") } else { ("r9", "r10") };
    emitter.emit_push_reg(fd);
    emit_fd_slot_address(emitter, FdTable::ConnectHost, fd, base, scratch);
    emitter.emit_load_from_address(fd, base, 0);
    emitter.emit_store_zero_to_address(base, 0);
    emitter.emit_store_zero_to_address(base, 8);
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.emit_pop_reg(fd);
}

/// Retires the owner-bearing connection host and all scalar descriptor-reuse state.
///
/// User-filter instances are intentionally excluded because their PHP lifecycle callbacks are
/// driven by the compiler integration layer. `fd` must be the target integer-result register.
pub fn emit_retire_fd_metadata(emitter: &mut impl Emitter, fd: &str) {
    emit_retire_fd_connect_host(emitter, fd);
    emit_clear_closed_fd_state(emitter, fd);
}

/// Clears the selected physical table entries for one descriptor.
fn emit_clear_fd_tables(emitter: &mut impl Emitter, fd: &str, tables: &[FdTable]) {
    let arm = emitter.arch() == Arch::AArch64;
    let (base, scratch) = if arm { ("x9", "x10") } else { ("r9", "r10") };
    for &table in tables {
        emit_fd_slot_address(emitter, table, fd, base, scratch);
        if table == FdTable::ChunkSize {
            emitter.instruction(if arm { "str xzr, [x9]" } else { "mov QWORD PTR [r9], 0" }); // clear the scalar-word state
        } else {
            emitter.instruction(if arm { "strb wzr, [x9]" } else { "mov BYTE PTR [r9], 0" }); // clear the scalar-byte state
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
pub fn emit_mark_standard_streams(emitter: &mut impl Emitter) {
    for fd in 0..3 {
        match emitter.arch() {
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
pub fn emit_mark_standard_streams_once_call(emitter: &mut impl Emitter) {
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
pub fn emit_mark_standard_streams_once(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: mark_standard_streams_once ---");
    emitter.label_global(MARK_STANDARD_STREAMS_ONCE);
    match emitter.arch() {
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
pub fn emit_fd_slot_grow(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fd_slot_grow ---");
    emitter.label_global("__rt_fd_slot_grow");
    match emitter.arch() {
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
fn emit_fd_slot_grow_aarch64(emitter: &mut impl Emitter) {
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
fn emit_fd_slot_grow_x86_64(emitter: &mut impl Emitter) {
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
pub fn emit_fd_table_clear(emitter: &mut impl Emitter) {
    emitter.blank();
    emitter.comment("--- runtime: fd_table_clear ---");
    emitter.label_global("__rt_fd_table_clear");
    match emitter.arch() {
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

/// Emits the request-boundary calls that clear every available growable fd table.
///
/// The allocated blocks and their capacities stay published for reuse by the next request.
pub fn emit_clear_all_fd_tables(emitter: &mut impl Emitter, include_iconv_options: bool) {
    for table in FdTable::ALL {
        if !table.exists_with_iconv_options(include_iconv_options) {
            continue;
        }
        let argument = emitter.int_arg_reg_name(0);
        emitter.emit_symbol_address(argument, table.symbol());
        emitter.emit_call_label("__rt_fd_table_clear");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Minimal common-symbol renderer used to verify Memoir-owned data geometry.
    struct TestTarget;

    impl DataTarget for TestTarget {
        /// Renders a stable test-only common declaration.
        fn common(&self, name: &str, bytes: usize) -> String {
            format!(".comm {name}, {bytes}, 8\n")
        }

        /// Renders a stable test-only aligned common declaration.
        fn aligned_common(&self, name: &str, bytes: usize, alignment: usize) -> String {
            format!(".comm {name}, {bytes}, {alignment}\n")
        }
    }

    /// `_php_wrapper_fds` starts on its inline block (so marking fds 0-2 at every phpext entry
    /// never reallocates), while the other tables start empty and allocate on first write.
    #[test]
    fn php_wrapper_table_starts_on_its_inline_block() {
        for include_iconv_options in [false, true] {
            let mut out = String::new();
            emit_fd_table_data(&mut out, &TestTarget, include_iconv_options);
            assert!(out.contains("_php_wrapper_fds:\n    .quad _php_wrapper_fds+40\n    .quad 256\n    .quad 0\n    .quad 0\n    .quad 1\n    .zero 256\n"), "{out}");
            assert!(out.contains("_eof_flags:\n    .quad 0\n    .quad 0\n"), "{out}");
            assert_eq!(out.contains("_iconv_write_options:"), include_iconv_options);
        }
    }
}
