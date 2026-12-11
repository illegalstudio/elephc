//! Purpose:
//! Owns fixed stream registration, synthetic-handle and zip metadata storage.
//!
//! Called from:
//! - Stream builtins, runtime stream adapters and web request reset emission.
//!
//! Key details:
//! - Callers select descriptors and retain control over PHP callbacks.
//! - Growable per-descriptor state lives in `fd_tables`; this module retains only bounded
//!   registration catalogs and synthetic-handle metadata with intrinsic capacity limits.

use std::mem::{offset_of, size_of};

use crate::{Arch, Emitter, data::StaticStorage};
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

/// Class-indexed native stream dispatch pointers.
#[derive(Clone, Copy)]
pub enum StreamClassTable {
    /// Methods and result adapters for a userspace stream wrapper.
    WrapperMethods,
    /// Optional context-property initializer for a userspace stream wrapper.
    WrapperContext,
    /// Methods for a userspace stream filter.
    FilterMethods,
}

impl StreamClassTable {
    /// Emits pointer entries in class-id order.
    pub fn append_rows(self, out: &mut String, rows: impl IntoIterator<Item = impl std::fmt::Display>) {
        use std::fmt::Write as _;
        let symbol = self.symbol();
        let _ = writeln!(out, ".p2align 3\n.globl {symbol}\n{symbol}:");
        for row in rows {
            let _ = writeln!(out, "    .quad {row}");
        }
    }

    /// Loads the entry indexed by the selected class id into a distinct destination.
    pub fn emit_load(self, emitter: &mut impl Emitter, destination: &str, class_id: &str) {
        debug_assert_ne!(destination, class_id);
        emitter.emit_symbol_address(destination, self.symbol());
        match emitter.arch() {
            Arch::AArch64 => emitter.instruction(&format!(
                "ldr {destination}, [{destination}, {class_id}, lsl #3]"
            )),                                                                 // index the class table in native pointer words
            Arch::X86_64 => emitter.instruction(&format!(
                "mov {destination}, QWORD PTR [{destination} + {class_id} * 8]"
            )),                                                                 // index the class table in native pointer words
        }
    }

    /// Returns the canonical symbol for this dispatch table.
    const fn symbol(self) -> &'static str {
        match self {
            Self::WrapperMethods => "_user_wrapper_vtable_ptrs",
            Self::WrapperContext => "_user_wrapper_context_ptrs",
            Self::FilterMethods => "_user_filter_vtable_ptrs",
        }
    }
}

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
pub const ZIP_STREAM_KINDS: StaticStorage = table("_zip_stream_kind", WRAPPER_HANDLE_CAPACITY, 1);
pub const ZIP_STREAM_URI_LENGTHS: StaticStorage = table("_zip_stream_uri_len", WRAPPER_HANDLE_CAPACITY, WORD);
pub const ZIP_STREAM_URIS: StaticStorage = table("_zip_stream_uri", WRAPPER_HANDLE_CAPACITY, ZIP_URI_SLOT_BYTES);
pub const ZIP_STREAM_MODE_LENGTHS: StaticStorage = table("_zip_stream_mode_len", WRAPPER_HANDLE_CAPACITY, WORD);
pub const ZIP_STREAM_MODES: StaticStorage = table("_zip_stream_mode", WRAPPER_HANDLE_CAPACITY, ZIP_MODE_SLOT_BYTES);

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

/// Clears bounded request-scoped wrapper and filter state after owned resources retire.
pub fn emit_request_state_clear(emitter: &mut impl Emitter) {
    for storage in [
        USER_WRAPPERS,
        USER_WRAPPER_HANDLES,
        USER_WRAPPER_CLOSE_DEPTHS,
        USER_FILTER_REGISTRY,
    ] {
        storage.emit_clear(emitter);
    }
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
    });                                                                         // combine the descriptor range with the selected slot index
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
    emit_borrow_wrapper_owner_from_fd(emitter, receiver, receiver, missing);
}

/// Resolves a validated synthetic fd from a caller-selected register into a live receiver.
pub fn emit_borrow_wrapper_owner_from_fd(
    emitter: &mut impl Emitter, fd: &str, receiver: &str, missing: &str,
) {
    let (index, table) = emit_check_wrapper_index(emitter, fd, missing);
    emit_load_wrapper_owner(emitter, table, index, receiver);
    emitter.emit_branch_if_zero_wide(receiver, missing);
}

/// Branches when a descriptor does not carry the user-wrapper marker.
pub fn emit_branch_if_not_wrapper_fd(emitter: &mut impl Emitter, fd: &str, ordinary: &str) {
    match emitter.arch() {
        Arch::AArch64 => emitter.instruction(&format!("tst {fd}, #{WRAPPER_FD_BASE:#x}")), // test the synthetic wrapper bit
        Arch::X86_64 => emitter.instruction(&format!("test {fd}, {WRAPPER_FD_BASE:#x}")),   // test the synthetic wrapper bit
    }
    emitter.emit_branch_if_equal_wide(ordinary);
}

/// Locates a synthetic handle slot and rejects values outside the wrapper table.
pub(super) fn emit_check_wrapper_index(
    emitter: &mut impl Emitter, fd: &str, missing: &str,
) -> (&'static str, &'static str) {
    match emitter.arch() {
        Arch::AArch64 => {
            emitter.emit_load_int_immediate("x9", i64::from(WRAPPER_FD_BASE));
            emitter.instruction(&format!("sub x9, {fd}, x9"));                  // translate the descriptor to its slot index
            emitter.instruction(&format!("cmp x9, #{WRAPPER_HANDLE_CAPACITY}")); // reject out-of-range descriptors
            emitter.instruction(&format!("b.hs {missing}"));                    // a foreign descriptor has no wrapper owner
            ("x9", "x10")
        }
        Arch::X86_64 => {
            emitter.emit_reg_move("r9", fd);
            emitter.instruction(&format!("sub r9, {WRAPPER_FD_BASE}"));         // translate the descriptor to its slot index
            emitter.instruction(&format!("cmp r9, {WRAPPER_HANDLE_CAPACITY}")); // reject out-of-range descriptors
            emitter.instruction(&format!("jae {missing}"));                     // a foreign descriptor has no wrapper owner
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
