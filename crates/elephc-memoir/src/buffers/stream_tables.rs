//! Purpose:
//! Owns fixed native stream tables and their indexed storage operations.
//!
//! Called from:
//! - Stream builtins, runtime stream adapters and web request reset emission.
//!
//! Key details:
//! - Callers select descriptors and retain control over PHP callbacks.
//! - Table declarations and reset byte counts share the same geometry.

use std::mem::{offset_of, size_of};

use crate::{abi, Arch, Emitter, data::StaticStorage};

/// Number of ordinary fd entries in the stream side tables.
pub const FD_CAPACITY: usize = 256;
/// Number of wrapper registrations.
pub const WRAPPER_REGISTRATION_CAPACITY: usize = 64;
/// Number of live synthetic wrapper handles.
pub(crate) const WRAPPER_HANDLE_CAPACITY: usize = 256;
/// Base of the synthetic descriptor range backed by the wrapper owner table.
pub const WRAPPER_FD_BASE: u32 = 0x40000000;
/// Number of filter registrations.
pub const FILTER_REGISTRATION_CAPACITY: usize = 128;
/// Shift from a wrapper or filter registration index to a two-pair row.
pub(crate) const REGISTRATION_SHIFT: usize = 5;
/// Width of one pair of independently owned registration strings.
pub const REGISTRATION_BYTES: usize = 1 << REGISTRATION_SHIFT;

const WORD: usize = 8;
const HOST_PAIR_SHIFT: usize = 4;
const ZIP_URI_SHIFT: usize = 8;
const ZIP_MODE_SHIFT: usize = 4;

/// One native method entry in a per-class user-wrapper vtable.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum UserWrapperMethod {
    /// `stream_open`.
    StreamOpen = 0,
    /// `stream_close`.
    StreamClose = 1,
    /// `stream_read`.
    StreamRead = 2,
    /// `stream_write`.
    StreamWrite = 3,
    /// `stream_eof`.
    StreamEof = 4,
    /// `stream_tell`.
    StreamTell = 5,
    /// `stream_seek`.
    StreamSeek = 6,
    /// `stream_flush`.
    StreamFlush = 7,
    /// `stream_stat`.
    StreamStat = 8,
    /// `url_stat`.
    UrlStat = 9,
    /// `stream_cast`.
    StreamCast = 10,
    /// `stream_lock`.
    StreamLock = 11,
    /// `stream_truncate`.
    StreamTruncate = 12,
    /// `stream_set_option`.
    StreamSetOption = 13,
    /// `stream_metadata`.
    StreamMetadata = 14,
    /// `unlink`.
    Unlink = 15,
    /// `rename`.
    Rename = 16,
    /// `mkdir`.
    Mkdir = 17,
    /// `rmdir`.
    Rmdir = 18,
    /// `dir_opendir`.
    DirOpendir = 19,
    /// `dir_readdir`.
    DirReaddir = 20,
    /// `dir_closedir`.
    DirClosedir = 21,
    /// `dir_rewinddir`.
    DirRewinddir = 22,
}

impl UserWrapperMethod {
    /// Every method in physical slot order.
    pub const ALL: [Self; 23] = [
        Self::StreamOpen,
        Self::StreamClose,
        Self::StreamRead,
        Self::StreamWrite,
        Self::StreamEof,
        Self::StreamTell,
        Self::StreamSeek,
        Self::StreamFlush,
        Self::StreamStat,
        Self::UrlStat,
        Self::StreamCast,
        Self::StreamLock,
        Self::StreamTruncate,
        Self::StreamSetOption,
        Self::StreamMetadata,
        Self::Unlink,
        Self::Rename,
        Self::Mkdir,
        Self::Rmdir,
        Self::DirOpendir,
        Self::DirReaddir,
        Self::DirClosedir,
        Self::DirRewinddir,
    ];

    /// Returns the PHP method name stored in this slot.
    pub const fn name(self) -> &'static str {
        match self {
            Self::StreamOpen => "stream_open",
            Self::StreamClose => "stream_close",
            Self::StreamRead => "stream_read",
            Self::StreamWrite => "stream_write",
            Self::StreamEof => "stream_eof",
            Self::StreamTell => "stream_tell",
            Self::StreamSeek => "stream_seek",
            Self::StreamFlush => "stream_flush",
            Self::StreamStat => "stream_stat",
            Self::UrlStat => "url_stat",
            Self::StreamCast => "stream_cast",
            Self::StreamLock => "stream_lock",
            Self::StreamTruncate => "stream_truncate",
            Self::StreamSetOption => "stream_set_option",
            Self::StreamMetadata => "stream_metadata",
            Self::Unlink => "unlink",
            Self::Rename => "rename",
            Self::Mkdir => "mkdir",
            Self::Rmdir => "rmdir",
            Self::DirOpendir => "dir_opendir",
            Self::DirReaddir => "dir_readdir",
            Self::DirClosedir => "dir_closedir",
            Self::DirRewinddir => "dir_rewinddir",
        }
    }

    /// Returns the method's bit and word index.
    pub const fn slot(self) -> usize {
        self as usize
    }

    /// Returns the method pointer's byte displacement.
    pub const fn offset(self) -> usize {
        self.slot() * WORD
    }
}

/// Number of native method slots in one user-wrapper vtable.
pub const USER_WRAPPER_VTABLE_SLOTS: usize = UserWrapperMethod::ALL.len();

/// Wrapper callbacks whose native return needs boxing or retirement.
pub const USER_WRAPPER_ADAPTED_RETURNS: [UserWrapperMethod; 6] = [
    UserWrapperMethod::StreamClose,
    UserWrapperMethod::DirClosedir,
    UserWrapperMethod::DirRewinddir,
    UserWrapperMethod::StreamStat,
    UserWrapperMethod::UrlStat,
    UserWrapperMethod::StreamSetOption,
];
/// Cleanup for a PHP callback that may transfer an owned string pair.
pub const USER_WRAPPER_DISCARD_STRING: &str = "__rt_user_wrapper_discard_string";
/// Cleanup for a PHP callback that may transfer one owned heap pointer.
pub const USER_WRAPPER_DISCARD_HEAP: &str = "__rt_user_wrapper_discard_heap";
/// Cleanup for a PHP callback that returns a native reference cell.
pub const USER_WRAPPER_DISCARD_REFERENCE: &str = "__rt_user_wrapper_discard_reference";

/// One per-class user-wrapper dispatch descriptor.
#[repr(C)]
pub struct UserWrapperVtable<T> {
    /// Native method entries in [`UserWrapperMethod`] order.
    pub methods: [T; USER_WRAPPER_VTABLE_SLOTS],
    /// Bit mask of methods whose undeclared result is boxed.
    pub boxed_result_mask: T,
    /// Erased representation tag returned by `stream_cast`.
    pub cast_result_tag: T,
    /// Optional entries to consume the result in its physical ABI.
    pub result_adapters: [T; USER_WRAPPER_ADAPTED_RETURNS.len()],
}

impl<T> UserWrapperVtable<T> {
    /// Returns the native words in their physical vtable order.
    pub fn into_words(self) -> impl Iterator<Item = T> {
        self.methods
            .into_iter()
            .chain([self.boxed_result_mask, self.cast_result_tag])
            .chain(self.result_adapters)
    }
}

/// Words occupied by one per-class user-wrapper vtable.
pub const USER_WRAPPER_VTABLE_WORDS: usize = size_of::<UserWrapperVtable<u64>>() / WORD;
/// Byte offset of the boxed-result mask.
const USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET: usize =
    offset_of!(UserWrapperVtable<u64>, boxed_result_mask);
/// Byte offset of the erased `stream_cast` result tag.
const USER_WRAPPER_VTABLE_CAST_RESULT_OFFSET: usize =
    offset_of!(UserWrapperVtable<u64>, cast_result_tag);
const RESULT_ADAPTERS: usize = offset_of!(UserWrapperVtable<u64>, result_adapters);

const _: () = assert!(USER_WRAPPER_VTABLE_SLOTS == 23);
const _: () = assert!(USER_WRAPPER_VTABLE_WORDS == 31);

/// Loads one statically selected native method from a materialized user-wrapper vtable.
pub fn emit_load_user_wrapper_method(
    emitter: &mut impl Emitter,
    destination: &str,
    vtable: &str,
    method: UserWrapperMethod,
) {
    emitter.emit_load_from_address(destination, vtable, method.offset());
}

/// Loads one dynamically selected native method from a materialized user-wrapper vtable.
pub fn emit_load_user_wrapper_method_slot(
    emitter: &mut impl Emitter,
    destination: &str,
    vtable: &str,
    slot: &str,
) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!(
            "ldr {destination}, [{vtable}, {slot}, lsl #3]"
        )),                                                                     // load the selected wrapper method word
        Arch::X86_64 => emitter.instruction(&format!(
            "mov {destination}, QWORD PTR [{vtable} + {slot} * 8]"
        )),                                                                     // load the selected wrapper method word
    }
}

/// Loads the boxed-result mask from a materialized user-wrapper vtable.
pub fn emit_load_user_wrapper_boxed_mask(
    emitter: &mut impl Emitter,
    destination: &str,
    vtable: &str,
) {
    emitter.emit_load_from_address(destination, vtable, USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET);
}

/// Loads the erased `stream_cast` result tag from a materialized user-wrapper vtable.
pub fn emit_load_user_wrapper_cast_result_tag(
    emitter: &mut impl Emitter,
    destination: &str,
    vtable: &str,
) {
    emitter.emit_load_from_address(destination, vtable, USER_WRAPPER_VTABLE_CAST_RESULT_OFFSET);
}

/// Loads the optional adapter without disturbing the wrapper method arguments.
pub fn emit_load_user_wrapper_result_adapter(
    emitter: &mut impl Emitter, vtable: &str, method: UserWrapperMethod,
) {
    if let Some(slot) = USER_WRAPPER_ADAPTED_RETURNS.iter().position(|&entry| entry == method) {
        let (_, adapter) = wrapper_result_call_registers(emitter.arch());
        emitter.emit_load_from_address(adapter, vtable, RESULT_ADAPTERS + slot * WORD);
    }
}

/// Preserves the adapter through the call and gives it the exact native result and owner marker.
pub fn emit_adapted_user_wrapper_call(emitter: &mut impl Emitter, no_adapter: &str) {
    let (method, adapter) = wrapper_result_call_registers(emitter.arch());
    emitter.emit_push_reg(adapter);
    emitter.emit_call_reg(method);
    emitter.emit_pop_reg(adapter);
    emitter.emit_branch_if_zero_wide(adapter, no_adapter);
    emitter.emit_call_reg(adapter);
}

/// Keeps the adapter out of the argument registers and the return owner marker.
fn wrapper_result_call_registers(arch: Arch) -> (&'static str, &'static str) {
    match arch {
        Arch::AArch64 => ("x11", "x12"),
        Arch::X86_64 => ("r11", "r9"),
    }
}

/// Bytes reserved for one synthetic stream URI.
pub(crate) const ZIP_URI_SLOT_BYTES: usize = 1 << ZIP_URI_SHIFT;
/// Maximum stored URI bytes, leaving one byte of spare capacity.
pub(crate) const ZIP_URI_MAX_BYTES: usize = ZIP_URI_SLOT_BYTES - 1;
/// Bytes reserved for one synthetic stream fopen mode.
pub(crate) const ZIP_MODE_SLOT_BYTES: usize = 1 << ZIP_MODE_SHIFT;
/// Maximum stored mode bytes, leaving one byte of spare capacity.
pub(crate) const ZIP_MODE_MAX_BYTES: usize = ZIP_MODE_SLOT_BYTES - 1;

/// One per-class user-filter dispatch and storage descriptor.
#[repr(C)]
pub struct UserFilterVtable<T> {
    /// Native `filter` entry.
    pub filter: T,
    /// Optional native `onCreate` entry.
    pub on_create: T,
    /// Optional native `onClose` entry.
    pub on_close: T,
    /// Whether `filter` uses PHP's four-argument brigade contract.
    pub brigade_arity: T,
    /// Byte offset of the declared `params` property, or zero.
    pub params_offset: T,
    /// Bit mask of boxed visible parameter representations.
    pub boxed_params: T,
}

impl<T> UserFilterVtable<T> {
    /// Returns the native words in their physical vtable order.
    pub fn into_words(self) -> [T; 6] {
        [
            self.filter,
            self.on_create,
            self.on_close,
            self.brigade_arity,
            self.params_offset,
            self.boxed_params,
        ]
    }
}

/// Selects one word from a per-class user-filter vtable.
#[derive(Clone, Copy)]
pub enum UserFilterVtableField {
    /// Native `filter` entry.
    Filter,
    /// Optional native `onCreate` entry.
    OnCreate,
    /// Optional native `onClose` entry.
    OnClose,
    /// Whether `filter` uses PHP's four-argument brigade contract.
    BrigadeArity,
    /// Byte offset of the declared `params` property, or zero.
    ParamsOffset,
    /// Bit mask of boxed visible parameter representations.
    BoxedParams,
}

impl UserFilterVtableField {
    /// Returns the field displacement inside one native user-filter vtable.
    const fn offset(self) -> usize {
        match self {
            Self::Filter => offset_of!(UserFilterVtable<u64>, filter),
            Self::OnCreate => offset_of!(UserFilterVtable<u64>, on_create),
            Self::OnClose => offset_of!(UserFilterVtable<u64>, on_close),
            Self::BrigadeArity => offset_of!(UserFilterVtable<u64>, brigade_arity),
            Self::ParamsOffset => offset_of!(UserFilterVtable<u64>, params_offset),
            Self::BoxedParams => offset_of!(UserFilterVtable<u64>, boxed_params),
        }
    }
}

/// Words occupied by one per-class user-filter vtable.
pub const USER_FILTER_VTABLE_WORDS: usize = size_of::<UserFilterVtable<u64>>() / WORD;

const _: () = assert!(USER_FILTER_VTABLE_WORDS == 6);

/// One word inside a wrapper or user-filter registration row.
#[derive(Clone, Copy)]
pub enum RegistrationField {
    /// Pointer to the registered protocol or filter name.
    NamePointer,
    /// Byte length of the registered protocol or filter name.
    NameLength,
    /// Pointer to the registered wrapper or filter class name.
    ClassPointer,
    /// Byte length of the registered wrapper or filter class name.
    ClassLength,
}

impl RegistrationField {
    /// Returns the native byte offset of this field inside a registration row.
    const fn offset(self) -> usize {
        match self {
            Self::NamePointer => 0,
            Self::NameLength => WORD,
            Self::ClassPointer => 2 * WORD,
            Self::ClassLength => 3 * WORD,
        }
    }
}

/// Selects one per-handle synthetic stream string field.
#[derive(Clone, Copy)]
pub enum ZipMetadataString {
    /// Reported stream URI.
    Uri,
    /// Exact fopen mode.
    Mode,
}

impl ZipMetadataString {
    /// Returns the byte storage for this field.
    const fn storage(self) -> StaticStorage {
        match self {
            Self::Uri => ZIP_STREAM_URIS,
            Self::Mode => ZIP_STREAM_MODES,
        }
    }

    /// Returns the parallel word table containing stored byte lengths.
    const fn length_storage(self) -> StaticStorage {
        match self {
            Self::Uri => ZIP_STREAM_URI_LENGTHS,
            Self::Mode => ZIP_STREAM_MODE_LENGTHS,
        }
    }

    /// Returns the shift from a checked handle index to its byte window.
    const fn shift(self) -> usize {
        match self {
            Self::Uri => ZIP_URI_SHIFT,
            Self::Mode => ZIP_MODE_SHIFT,
        }
    }

    /// Returns the maximum number of bytes stored in one window.
    pub const fn max_bytes(self) -> usize {
        match self {
            Self::Uri => ZIP_URI_MAX_BYTES,
            Self::Mode => ZIP_MODE_MAX_BYTES,
        }
    }
}

/// Defines the bytes reserved for one table from its number of rows and stride.
const fn table(symbol: &'static str, count: usize, stride: usize) -> StaticStorage {
    StaticStorage { symbol, bytes: count * stride }
}

pub const USER_WRAPPERS: StaticStorage = table("_user_wrappers", WRAPPER_REGISTRATION_CAPACITY, REGISTRATION_BYTES);
pub const USER_WRAPPER_HANDLES: StaticStorage = table("_user_wrapper_handles", WRAPPER_HANDLE_CAPACITY, WORD);
/// Depth of callbacks that temporarily prohibit a manual stream close.
pub const USER_WRAPPER_CLOSE_DEPTHS: StaticStorage =
    table("_user_wrapper_close_depths", WRAPPER_HANDLE_CAPACITY, WORD);
pub const USER_FILTER_REGISTRY: StaticStorage = table("_user_filter_registry", FILTER_REGISTRATION_CAPACITY, REGISTRATION_BYTES);
pub const USER_FILTER_INSTANCES: StaticStorage = table("_user_filter_instances", FD_CAPACITY, 2 * WORD);
pub const DIR_HANDLES: StaticStorage = table("_dir_handles", FD_CAPACITY, WORD);
pub const GLOB_HANDLES: StaticStorage = table("_glob_handles", FD_CAPACITY, WORD);
pub const POPEN_FILES: StaticStorage = table("_popen_files", FD_CAPACITY, WORD);
pub const ICONV_HANDLES: StaticStorage = table("_iconv_handles", FD_CAPACITY, WORD);
pub const ICONV_WRITE_OPTIONS: StaticStorage = table("_iconv_write_options", FD_CAPACITY, 1);
pub const BZIP2_HANDLES: StaticStorage = table("_bzstream_handles", FD_CAPACITY, WORD);
pub const ZLIB_HANDLES: StaticStorage = table("_zstream_handles", FD_CAPACITY, WORD);
/// One TLS session per descriptor up to the Linux RLIMIT_NOFILE maximum.
pub const TLS_SESSION_SLOTS: usize = 1_048_576;
pub const TLS_SESSIONS: StaticStorage = table("_tls_sessions", TLS_SESSION_SLOTS, WORD);
pub const READ_FILTERS: StaticStorage = table("_stream_read_filters", FD_CAPACITY, 1);
pub const WRITE_FILTERS: StaticStorage = table("_stream_write_filters", FD_CAPACITY, 1);
pub const EOF_FLAGS: StaticStorage = table("_eof_flags", FD_CAPACITY, 1);
pub const CHUNK_SIZES: StaticStorage = table("_stream_chunk_size", FD_CAPACITY, WORD);
pub const CONNECT_HOSTS: StaticStorage = table("_stream_connect_host", FD_CAPACITY, 1 << HOST_PAIR_SHIFT);
pub const ZIP_STREAM_KINDS: StaticStorage = table("_zip_stream_kind", WRAPPER_HANDLE_CAPACITY, 1);
pub const ZIP_STREAM_URI_LENGTHS: StaticStorage = table("_zip_stream_uri_len", WRAPPER_HANDLE_CAPACITY, WORD);
pub const ZIP_STREAM_URIS: StaticStorage = table("_zip_stream_uri", WRAPPER_HANDLE_CAPACITY, ZIP_URI_SLOT_BYTES);
pub const ZIP_STREAM_MODE_LENGTHS: StaticStorage = table("_zip_stream_mode_len", WRAPPER_HANDLE_CAPACITY, WORD);
pub const ZIP_STREAM_MODES: StaticStorage = table("_zip_stream_mode", WRAPPER_HANDLE_CAPACITY, ZIP_MODE_SLOT_BYTES);

/// Loads the TLS session handle selected by a checked file descriptor.
pub fn emit_load_tls_session(
    emitter: &mut impl Emitter,
    destination: &str,
    fd: &str,
    base: &str,
) {
    TLS_SESSIONS.emit_load_indexed_word(emitter, destination, fd, base);
}

/// Stores a TLS session handle selected by a checked file descriptor.
pub fn emit_store_tls_session(
    emitter: &mut impl Emitter,
    source: &str,
    fd: &str,
    base: &str,
) {
    TLS_SESSIONS.emit_store_indexed_word(emitter, source, fd, base);
}

/// Clears the TLS session handle selected by a checked file descriptor.
pub fn emit_clear_tls_session(emitter: &mut impl Emitter, fd: &str, base: &str) {
    TLS_SESSIONS.emit_clear_indexed_word(emitter, fd, base);
}

/// Loads the Apple iconv option byte selected by a checked file descriptor.
pub fn emit_load_iconv_write_options(
    emitter: &mut impl Emitter,
    destination: &str,
    fd: &str,
    base: &str,
) {
    ICONV_WRITE_OPTIONS.emit_load_indexed_byte(emitter, destination, fd, base);
}

/// Stores the Apple iconv option byte selected by a checked file descriptor.
pub fn emit_store_iconv_write_options(
    emitter: &mut impl Emitter,
    source: &str,
    fd: &str,
    base: &str,
) {
    ICONV_WRITE_OPTIONS.emit_store_indexed_byte(emitter, source, fd, base);
}

/// Declares all per-handle synthetic stream metadata tables.
pub fn append_zip_metadata(out: &mut String, target: &impl crate::data::DataTarget) {
    for storage in [
        ZIP_STREAM_KINDS,
        ZIP_STREAM_URI_LENGTHS,
        ZIP_STREAM_URIS,
        ZIP_STREAM_MODE_LENGTHS,
        ZIP_STREAM_MODES,
    ] {
        storage.append(out, target);
    }
}

/// Loads one synthetic stream kind selected by a checked handle index.
pub fn emit_load_zip_kind(
    emitter: &mut impl Emitter,
    destination: &str,
    index: &str,
    base: &str,
) {
    ZIP_STREAM_KINDS.emit_load_indexed_byte(emitter, destination, index, base);
}

/// Stores one synthetic stream kind selected by a checked handle index.
pub fn emit_store_zip_kind(
    emitter: &mut impl Emitter,
    source: &str,
    index: &str,
    base: &str,
) {
    ZIP_STREAM_KINDS.emit_store_indexed_byte(emitter, source, index, base);
}

/// Addresses one synthetic stream string window selected by a checked handle index.
pub fn emit_zip_string_slot_address(
    emitter: &mut impl Emitter,
    field: ZipMetadataString,
    destination: &str,
    index: &str,
    scratch: &str,
) {
    field.storage().emit_address(emitter, destination);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!(
            "add {destination}, {destination}, {index}, lsl #{}",
            field.shift()
        )),                                                                     // project the selected fixed-width metadata slot
        Arch::X86_64 => {
            emitter.emit_reg_move(scratch, index);
            emitter.instruction(&format!("shl {scratch}, {}", field.shift()));  // scale the metadata index by its slot width
            emitter.instruction(&format!("add {destination}, {scratch}"));      // project the selected metadata slot
        }
    }
}

/// Loads the stored length for one synthetic stream string.
pub fn emit_load_zip_string_length(
    emitter: &mut impl Emitter,
    field: ZipMetadataString,
    destination: &str,
    index: &str,
    base: &str,
) {
    field.length_storage().emit_load_indexed_word(emitter, destination, index, base);
}

/// Stores the copied length for one synthetic stream string.
pub fn emit_store_zip_string_length(
    emitter: &mut impl Emitter,
    field: ZipMetadataString,
    source: &str,
    index: &str,
    base: &str,
) {
    field.length_storage().emit_store_indexed_word(emitter, source, index, base);
}

/// Clears the request's stream side tables after request-owned resources have been closed.
pub fn emit_request_clear(emitter: &mut impl Emitter) {
    for storage in [
        USER_WRAPPERS, USER_WRAPPER_HANDLES, USER_WRAPPER_CLOSE_DEPTHS, USER_FILTER_REGISTRY, USER_FILTER_INSTANCES,
        DIR_HANDLES, GLOB_HANDLES, POPEN_FILES, ICONV_HANDLES, BZIP2_HANDLES, ZLIB_HANDLES,
        READ_FILTERS, WRITE_FILTERS, EOF_FLAGS, CHUNK_SIZES, CONNECT_HOSTS,
    ] {
        storage.emit_clear(emitter);
    }
}

/// Addresses the host pair at a checked fd. x86_64 consumes the index register.
pub fn emit_connect_host_slot(emitter: &mut impl Emitter, base: &str, index: &str) {
    CONNECT_HOSTS.emit_address(emitter, base);
    emit_connect_host_offset(emitter, base, index);
}

/// Addresses one wrapper or user-filter registration row selected by its checked index.
pub fn emit_registration_entry_address(
    storage: StaticStorage,
    emitter: &mut impl Emitter,
    destination: &str,
    index: &str,
    base: &str,
) {
    storage.emit_address(emitter, base);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!(
            "add {destination}, {base}, {index}, lsl #{REGISTRATION_SHIFT}"
        )),                                                                     // project the selected registration record
        Arch::X86_64 => {
            emitter.instruction(&format!("mov {destination}, {index}"));        // copy the registration index for scaling
            emitter.instruction(&format!("shl {destination}, {REGISTRATION_SHIFT}")); // scale by the registration record width
            emitter.instruction(&format!("add {destination}, {base}"));         // project the selected registration record
        }
    }
}

/// Loads one typed word from a materialized registration row.
pub fn emit_load_registration_field(
    emitter: &mut impl Emitter,
    destination: &str,
    entry: &str,
    field: RegistrationField,
) {
    emitter.emit_load_from_address(destination, entry, field.offset());
}

/// Loads one typed word from a per-class user-filter vtable.
pub fn emit_load_user_filter_vtable_field(
    emitter: &mut impl Emitter,
    destination: &str,
    vtable: &str,
    field: UserFilterVtableField,
) {
    emitter.emit_load_from_address(destination, vtable, field.offset());
}

/// Stores one typed word into a materialized registration row.
pub fn emit_store_registration_field(
    emitter: &mut impl Emitter,
    source: &str,
    entry: &str,
    field: RegistrationField,
) {
    emitter.emit_store_to_address(source, entry, field.offset());
}

/// Clears one typed word in a materialized registration row.
pub fn emit_clear_registration_field(
    emitter: &mut impl Emitter,
    entry: &str,
    field: RegistrationField,
) {
    emitter.emit_store_zero_to_address(entry, field.offset());
}

/// Adds the fd offset after the caller materializes the base and reloads the index.
fn emit_connect_host_offset(emitter: &mut impl Emitter, base: &str, index: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("add {base}, {base}, {index}, lsl #{HOST_PAIR_SHIFT}")); // address the checked descriptor's host pair
        }
        Arch::X86_64 => {
            emitter.instruction(&format!("shl {index}, {HOST_PAIR_SHIFT}"));    // scale the index by the host pair stride
            emitter.instruction(&format!("add {base}, {index}"));               // address the checked descriptor's host pair
        }
    }
}

/// Persists the selected host and publishes its pair using the existing stash frame.
pub fn emit_stash_connect_host(emitter: &mut impl Emitter) {
    emitter.emit_call_label("__rt_str_persist");
    let (base, index) = match emitter.arch() {
        Arch::AArch64 => ("x10", "x9"),
        Arch::X86_64 => ("r10", "r9"),
    };
    CONNECT_HOSTS.emit_address(emitter, base);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction("ldr x9, [sp, #0]"),               // reload the descriptor index
        Arch::X86_64 => emitter.instruction("mov r9, QWORD PTR [rbp - 8]"),     // reload the descriptor index
    }
    emit_connect_host_offset(emitter, base, index);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction("str x1, [x10, #0]");                           // publish the persisted host pointer
            emitter.instruction("str x2, [x10, #8]");                           // publish the persisted host length
        }
        Arch::X86_64 => {
            emitter.instruction("mov QWORD PTR [r10 + 0], rax");                // publish the persisted host pointer
            emitter.instruction("mov QWORD PTR [r10 + 8], rdx");                // publish the persisted host length
        }
    }
}

/// Detaches a closed fd's string owner and clears the scalar state associated with the fd.
pub fn emit_retire_fd_metadata(emitter: &mut impl Emitter) {
    let fd = emitter.int_result_reg();
    let base = match emitter.arch() {
        Arch::AArch64 => "x9",
        Arch::X86_64 => "r9",
    };
    emitter.emit_push_reg(fd);
    emit_connect_host_slot(emitter, base, fd);
    emitter.emit_load_from_address(fd, base, 0);
    emitter.emit_store_zero_to_address(base, 0);
    emitter.emit_store_zero_to_address(base, WORD);
    emitter.emit_call_label("__rt_heap_free_safe");
    emitter.emit_pop_reg(fd);

    for table in [READ_FILTERS, WRITE_FILTERS, EOF_FLAGS] {
        table.emit_clear_indexed_byte(emitter, fd, base);
    }
    CHUNK_SIZES.emit_clear_indexed_word(emitter, fd, base);
}

/// Scans for a vacant wrapper slot, leaving the table base and index live.
pub(super) fn emit_find_wrapper_slot(emitter: &mut impl Emitter, scan: &str, found: &str, full: &str) {
    match emitter.arch() {
        Arch::AArch64 => {
            USER_WRAPPER_HANDLES.emit_address(emitter, "x10");
            emitter.instruction("mov x12, #0");                                 // start at the first wrapper slot
            emitter.label(scan);
            emitter.instruction(&format!("cmp x12, #{WRAPPER_HANDLE_CAPACITY}")); // check whether the table is full
            emitter.instruction(&format!("b.ge {full}"));                       // let the caller retire the unpublished owner
            emitter.instruction("ldr x13, [x10, x12, lsl #3]");                 // load the wrapper owner
            emitter.instruction(&format!("cbz x13, {found}"));                  // select this vacant slot
            emitter.instruction("add x12, x12, #1");                            // advance one slot
            emitter.instruction(&format!("b {scan}"));                          // examine the next slot
        }
        Arch::X86_64 => {
            USER_WRAPPER_HANDLES.emit_address(emitter, "r10");
            emitter.instruction("xor r12, r12");                                // start at the first wrapper slot
            emitter.label(scan);
            emitter.instruction(&format!("cmp r12, {WRAPPER_HANDLE_CAPACITY}")); // check whether the table is full
            emitter.instruction(&format!("jge {full}"));                        // let the caller retire the unpublished owner
            emitter.instruction("mov r13, QWORD PTR [r10 + r12 * 8]");          // load the wrapper owner
            emitter.instruction("test r13, r13");                               // identify a vacant slot
            emitter.instruction(&format!("jz {found}"));                        // select this vacant slot
            emitter.instruction("inc r12");                                     // advance one slot
            emitter.instruction(&format!("jmp {scan}"));                        // examine the next slot
        }
    }
    emitter.label(found);
}

/// Transfers the wrapper object in the scan's owner register into the selected slot.
pub(super) fn emit_publish_wrapper_owner(emitter: &mut impl Emitter) {
    USER_WRAPPER_HANDLES.emit_store_indexed_word(
        emitter,
        if emitter.arch() == Arch::AArch64 { "x13" } else { "r13" },
        if emitter.arch() == Arch::AArch64 { "x12" } else { "r12" },
        if emitter.arch() == Arch::AArch64 { "x10" } else { "r10" },
    );
}

/// Returns the descriptor for the handle slot just published by the allocator.
pub fn emit_published_wrapper_fd(emitter: &mut impl Emitter) {
    let result = emitter.int_result_reg();
    emitter.emit_load_int_immediate(result, i64::from(WRAPPER_FD_BASE));
    emitter.instruction(match emitter.arch() {
        Arch::AArch64 => "orr x0, x0, x12",
        Arch::X86_64 => "or rax, r12",
    }); // combine the descriptor range with the selected slot index
}

/// Detaches a valid wrapper descriptor's owner into the native result register.
pub fn emit_take_wrapper_owner(emitter: &mut impl Emitter, missing: &str) {
    let result = emitter.int_result_reg();
    let fd = emitter.int_arg_reg_name(0);
    let (index, table) = emit_check_wrapper_index(emitter, fd, missing);
    emit_load_wrapper_owner(emitter, table, index, result);
    emitter.emit_branch_if_int_result_zero(missing);
    emit_clear_wrapper_slot(emitter, table, index);
}

/// Borrows the receiver for a checked descriptor, leaving the slot index live.
pub fn emit_borrow_wrapper_owner(emitter: &mut impl Emitter, missing: &str) {
    let receiver = emitter.int_arg_reg_name(0);
    let (index, table) = emit_check_wrapper_index(emitter, receiver, missing);
    emit_load_wrapper_owner(emitter, table, index, receiver);
    emitter.emit_branch_if_zero_wide(receiver, missing);
}

/// Locates a synthetic handle slot and rejects values outside the wrapper table.
pub(super) fn emit_check_wrapper_index(
    emitter: &mut impl Emitter, fd: &str, missing: &str,
) -> (&'static str, &'static str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.emit_load_int_immediate("x9", i64::from(WRAPPER_FD_BASE));
            emitter.instruction(&format!("sub x9, {fd}, x9")); // translate the descriptor to its slot index
            emitter.instruction(&format!("cmp x9, #{WRAPPER_HANDLE_CAPACITY}")); // reject out-of-range descriptors
            emitter.instruction(&format!("b.hs {missing}")); // a foreign descriptor has no wrapper owner
            ("x9", "x10")
        }
        Arch::X86_64 => {
            emitter.emit_reg_move("r9", fd);
            emitter.instruction(&format!("sub r9, {WRAPPER_FD_BASE}")); // translate the descriptor to its slot index
            emitter.instruction(&format!("cmp r9, {WRAPPER_HANDLE_CAPACITY}")); // reject out-of-range descriptors
            emitter.instruction(&format!("jae {missing}")); // a foreign descriptor has no wrapper owner
            ("r9", "r10")
        }
    }
}

/// Borrows a wrapper owner and leaves the table address live for an optional detach.
pub fn emit_load_wrapper_owner(
    emitter: &mut impl Emitter, base: &str, index: &str, destination: &str,
) {
    USER_WRAPPER_HANDLES.emit_address(emitter, base);
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("ldr {destination}, [{base}, {index}, lsl #3]")), // borrow the selected wrapper object
        Arch::X86_64 => emitter.instruction(&format!("mov {destination}, QWORD PTR [{base} + {index} * 8]")), // borrow the selected wrapper object
    }
}

/// Clears the slot after its owner is moved to the caller's local storage.
pub fn emit_clear_wrapper_slot(emitter: &mut impl Emitter, base: &str, index: &str) {
    USER_WRAPPER_HANDLES.emit_clear_indexed_word(emitter, index, base);
}

/// Loads one user-filter instance selected by its linearized fd and direction index.
pub fn emit_load_filter_instance(
    emitter: &mut impl Emitter,
    destination: &str,
    index: &str,
    base: &str,
) {
    USER_FILTER_INSTANCES.emit_load_indexed_word(emitter, destination, index, base);
}

/// Publishes one user-filter instance selected by its linearized fd and direction index.
pub fn emit_store_filter_instance(
    emitter: &mut impl Emitter,
    source: &str,
    index: &str,
    base: &str,
) {
    USER_FILTER_INSTANCES.emit_store_indexed_word(emitter, source, index, base);
}

/// Detaches one user-filter instance selected by its linearized fd and direction index.
pub fn emit_clear_filter_instance(emitter: &mut impl Emitter, index: &str, base: &str) {
    USER_FILTER_INSTANCES.emit_clear_indexed_word(emitter, index, base);
}

/// Loads both adjacent direction owners and combines their presence into `destination`.
pub fn emit_load_filter_instance_pair_presence(
    emitter: &mut impl Emitter,
    destination: &str,
    second: &str,
    first_index: &str,
    base: &str,
) {
    USER_FILTER_INSTANCES.emit_address(emitter, base);
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.instruction(&format!("add {base}, {base}, {first_index}, lsl #3")); // project the selected filter pair
            emitter.instruction(&format!("ldp {destination}, {second}, [{base}]")); // load both filter instance owners
            emitter.instruction(&format!("orr {destination}, {destination}, {second}")); // combine pair presence into one predicate
        }
        Arch::X86_64 => {
            emitter.instruction(&format!(
                "mov {destination}, QWORD PTR [{base} + {first_index} * 8]"
            ));                                                                 // load the first filter instance owner
            emitter.instruction(&format!(
                "or {destination}, QWORD PTR [{base} + {first_index} * 8 + 8]"
            ));                                                                 // combine the second filter instance owner
        }
    }
}

#[cfg(test)]
mod layout_tests {
    use super::*;

    /// The typed method identities and metadata offsets describe one contiguous native table.
    #[test]
    fn user_wrapper_vtable_keeps_one_physical_slot_authority() {
        for (slot, method) in UserWrapperMethod::ALL.into_iter().enumerate() {
            assert_eq!(method.slot(), slot);
            assert_eq!(method.offset(), slot * WORD);
            assert!(!method.name().is_empty());
        }
        assert_eq!(
            USER_WRAPPER_VTABLE_BOXED_MASK_OFFSET,
            USER_WRAPPER_VTABLE_SLOTS * WORD
        );
        assert_eq!(
            USER_WRAPPER_VTABLE_CAST_RESULT_OFFSET,
            (USER_WRAPPER_VTABLE_SLOTS + 1) * WORD
        );

        let vtable = UserWrapperVtable {
            methods: std::array::from_fn(|slot| slot as u64),
            boxed_result_mask: USER_WRAPPER_VTABLE_SLOTS as u64,
            cast_result_tag: (USER_WRAPPER_VTABLE_SLOTS + 1) as u64,
            result_adapters: std::array::from_fn(|slot| {
                (USER_WRAPPER_VTABLE_SLOTS + 2 + slot) as u64
            }),
        };
        assert_eq!(
            vtable.into_words().collect::<Vec<_>>(),
            (0..USER_WRAPPER_VTABLE_WORDS as u64).collect::<Vec<_>>()
        );
    }
}

/// Transfers one independent instance owner to each selected direction and publishes its filter ID.
///
/// Reads the instance, descriptor, direction mask and ID from the native attach frame.
pub fn emit_publish_filter_pair(emitter: &mut impl Emitter) {
    match emitter.arch() {
        Arch::AArch64 => {
            // -- transfer one owner per published direction before onCreate can throw --
            emitter.instruction("ldr x0, [sp, #32]");                                   // restore the object through the native retain convention
            emitter.instruction("ldr x9, [sp, #8]");                                    // determine whether both directions share this instance
            emitter.instruction("cmp x9, #3");                                          // STREAM_FILTER_ALL publishes two owning table entries
            emitter.instruction("b.ne __rt_sfau_single_owner");                         // a single direction transfers the initial owner
            emitter.instruction("bl __rt_incref");                                      // retain the second direction's independent reference
            emitter.label("__rt_sfau_single_owner");
            emitter.instruction("ldr x0, [sp, #32]");                                   // reload obj , prepare the provisional instance for direction publication

            // -- record state per direction bit --
            emitter.instruction("ldr x4, [sp, #0]");                                    // reload fd
            emitter.instruction("ldr x5, [sp, #8]");                                    // reload mode
            emitter.instruction("ldr x6, [sp, #24]");                                   // reload resolved id (u8 in the low byte)
            // mode & 1 → read direction
            emitter.instruction("tst x5, #1");                                          // STREAM_FILTER_READ bit set?
            emitter.instruction("b.eq __rt_sfau_skip_read");                            // skip read-direction state otherwise
            emitter.instruction("add x11, x4, x4");                                     // fd*2 , read slot
            emit_store_filter_instance(emitter, "x0", "x11", "x10");
            READ_FILTERS.emit_store_indexed_byte(emitter, "w6", "x4", "x12");
            emitter.label("__rt_sfau_skip_read");

            // mode & 2 → write direction
            emitter.instruction("tst x5, #2");                                          // STREAM_FILTER_WRITE bit set?
            emitter.instruction("b.eq __rt_sfau_skip_write");                           // skip write-direction state otherwise
            emitter.instruction("add x11, x4, x4");                                     // fd*2
            emitter.instruction("add x11, x11, #1");                                    // fd*2 + 1 , write slot
            emit_store_filter_instance(emitter, "x0", "x11", "x10");
            WRITE_FILTERS.emit_store_indexed_byte(emitter, "w6", "x4", "x12");
            emitter.label("__rt_sfau_skip_write");
        }
        Arch::X86_64 => {
            // -- give each selected direction an independent owner before invoking onCreate --
            emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // restore the object through the native retain convention
            emitter.instruction("cmp QWORD PTR [rbp - 16], 3");                         // STREAM_FILTER_ALL publishes two owning table entries
            emitter.instruction("jne __rt_sfau_single_owner_x86");                      // one direction transfers the original reference
            emitter.instruction("call __rt_incref");                                    // retain a second owner for the other direction
            emitter.label("__rt_sfau_single_owner_x86");
            emitter.instruction("mov rax, QWORD PTR [rbp - 40]");                       // prepare the provisional instance for direction publication

            // -- record state per direction bit --
            emitter.instruction("mov rdi, QWORD PTR [rbp - 8]");                        // reload fd
            emitter.instruction("mov rsi, QWORD PTR [rbp - 16]");                       // reload mode
            emitter.instruction("mov rdx, QWORD PTR [rbp - 32]");                       // reload resolved id (u8 in the low byte)
            // mode & 1 → read direction
            emitter.instruction("test rsi, 1");                                         // STREAM_FILTER_READ bit set?
            emitter.instruction("jz __rt_sfau_skip_read_x86");                          // skip read-direction state otherwise
            emitter.instruction("mov r10, rdi");                                        // fd
            emitter.instruction("add r10, r10");                                        // fd*2 , read slot
            emit_store_filter_instance(emitter, "rax", "r10", "r9");
            READ_FILTERS.emit_store_indexed_byte(emitter, "dl", "rdi", "r11");
            emitter.label("__rt_sfau_skip_read_x86");

            // mode & 2 → write direction
            emitter.instruction("test rsi, 2");                                         // STREAM_FILTER_WRITE bit set?
            emitter.instruction("jz __rt_sfau_skip_write_x86");                         // skip write-direction state otherwise
            emitter.instruction("mov r10, rdi");                                        // fd
            emitter.instruction("add r10, r10");                                        // fd*2
            emitter.instruction("add r10, 1");                                          // fd*2 + 1 , write slot
            emit_store_filter_instance(emitter, "rax", "r10", "r9");
            WRITE_FILTERS.emit_store_indexed_byte(emitter, "dl", "rdi", "r11");
            emitter.label("__rt_sfau_skip_write_x86");
        }
    }
}

/// Detaches the selected per-direction owners and IDs into the native close frame.
///
/// A null selection detaches all user instances. Builtin IDs remain installed.
pub fn emit_detach_filter_pair(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    let (arg, result, frame, selected) = if arm { ("x0", "x0", "sp", "x1") } else { ("rdi", "rax", "rsp", "rsi") };
    abi::emit_store_to_address(emitter, arg, frame, 0);
    abi::emit_store_to_address(emitter, selected, frame, 24);
    emitter.instruction(if arm { "add x10, x0, x0" } else { "lea r10, [rdi + rdi]" }); // derive the read-direction table index
    for direction in 0..2 {
        let detach = format!("__rt_user_filter_detach_{direction}");
        let saved = format!("__rt_user_filter_saved_{direction}");
        if direction == 1 {
            emitter.instruction(if arm { "add x10, x10, #1" } else { "inc r10" }); // select the write-direction table slot
        }
        emit_load_filter_instance(
            emitter, result, if arm { "x10" } else { "r10" }, if arm { "x9" } else { "r9" },
        );
        emitter.instruction(if arm { "cmp x1, #0" } else { "test rsi, rsi" });  // zero selects the ordinary close of every direction
        emitter.instruction(&format!("{} {detach}", if arm { "b.eq" } else { "jz" })); // a full close has no object selection filter
        emitter.instruction(if arm { "cmp x0, x1" } else { "cmp rax, rsi" });   // a refused attach owns only matching provisional roots
        emitter.instruction(&format!("{} {detach}", if arm { "b.eq" } else { "je" })); // preserve unrelated direction instances
        abi::emit_load_int_immediate(emitter, result, 0);
        abi::emit_jump(emitter, &saved);
        emitter.label(&detach);
        emit_clear_filter_instance(
            emitter, if arm { "x10" } else { "r10" }, if arm { "x9" } else { "r9" },
        );
        emitter.instruction(if arm { "cmp x0, #0" } else { "test rax, rax" });  // preserve builtin filter IDs in slots without user objects
        emitter.instruction(&format!("{} {saved}", if arm { "b.eq" } else { "jz" })); // empty user slots have no filter ID to retire
        abi::emit_load_from_address(emitter, if arm { "x12" } else { "r8" }, frame, 0);
        let filter_table = if direction == 0 { READ_FILTERS } else { WRITE_FILTERS };
        filter_table.emit_clear_indexed_byte(
            emitter, if arm { "x12" } else { "r8" }, if arm { "x11" } else { "r11" },
        );
        emitter.label(&saved);
        abi::emit_store_to_address(emitter, result, frame, 8 + direction * 8);
    }
}

/// Roots both independently owned detached directions before the host calls user code.
pub fn emit_guard_detached_filter_pair(emitter: &mut impl Emitter) {
    let arm = emitter.arch() == Arch::AArch64;
    let (result, frame) = if arm { ("x0", "sp") } else { ("rax", "rsp") };
    abi::emit_load_from_address(emitter, result, frame, 8);
    abi::emit_load_from_address(emitter, if arm { "x11" } else { "r11" }, frame, 16);
    emitter.instruction(if arm { "orr x0, x0, x11" } else { "or rax, r11" });   // plain descriptors need no ownership guard publication
    emitter.instruction(if arm { "cmp x0, #0" } else { "test rax, rax" });      // avoid guard-chain work when both user-filter slots are empty
    emitter.instruction(&format!("{} __rt_user_filter_retire_done", if arm { "b.eq" } else { "jz" })); // return the descriptor directly when no user objects exist
    for (object, guard, x86_guard) in [(8, 48, 64), (16, 80, 32)] {
        abi::emit_load_from_address(emitter, result, frame, object);
        crate::guarded_owners::emit_publish_in_frame(emitter, guard, x86_guard);
    }
}
