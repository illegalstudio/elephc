//! Purpose:
//! Shared PHAR archive model, constants, buffers, and buffered-stream state.
//!
//! Called from:
//! - The focused PHAR parser, writer, FFI, and stream modules.
//!
//! Key details:
//! - Archive-family and compression metadata must survive read-modify-write cycles.

use super::*;

pub(super) const PHAR_FLAG_GZIP: u32 = 0x0000_1000;
pub(super) const PHAR_FLAG_BZIP2: u32 = 0x0000_2000;
pub(super) const PHAR_HDR_SIGNATURE: u32 = 0x0001_0000;
pub(super) const PHAR_FILE_MODE_0644: u32 = 0x0000_01a4;
#[cfg(test)]
pub(super) const PHAR_SHA1_SIGNATURE_TYPE: u32 = 0x0000_0002;
pub(super) const PHAR_SHA256_SIGNATURE_TYPE: u32 = 0x0000_0003;
pub(super) const PHAR_OPENSSL_SIGNATURE_TYPE: u32 = 0x0000_0010;
pub(super) const PHAR_OPENSSL_SHA256_SIGNATURE_TYPE: u32 = 0x0000_0011;
pub(super) const PHAR_OPENSSL_SHA512_SIGNATURE_TYPE: u32 = 0x0000_0012;
pub(super) const ZIP_METHOD_STORE: u16 = 0;
pub(super) const ZIP_METHOD_DEFLATE: u16 = 8;
/// ZIP method 12, bzip2: php loads an archive holding it (with ext/bz2), though this bridge
/// does not decode such an entry.
pub(super) const ZIP_METHOD_BZIP2: u16 = 12;
/// ZIP general-purpose flag bit 0: the entry is encrypted (traditional ZipCrypto).
pub(super) const ZIP_FLAG_ENCRYPTED: u16 = 0x0001;
/// ZIP general-purpose flag bit 3: sizes/CRC are in a trailing data descriptor.
pub(super) const ZIP_FLAG_DATA_DESCRIPTOR: u16 = 0x0008;
/// ZIP64 extended-information extra-field tag.
pub(super) const ZIP64_EXTRA_TAG: u16 = 0x0001;
/// 32-bit field value meaning "real value is in the ZIP64 extra field / EOCD64".
pub(super) const ZIP32_SENTINEL: u32 = 0xFFFF_FFFF;
/// 16-bit entry-count field value meaning "real count is in the EOCD64".
pub(super) const ZIP16_SENTINEL: u16 = 0xFFFF;
pub(super) const PHAR_WRITE_FD_BASE: usize = 0x5000_0000;
pub(super) const PHAR_WRITE_STREAM_LIMIT: usize = 32;
/// Largest allowed decompression expansion for one compressed archive entry.
pub(super) const MAX_PHAR_DECOMPRESSION_RATIO: usize = 1_024;
/// Absolute ceiling for one decoded PHAR, TAR, or ZIP entry.
pub(super) const MAX_PHAR_ENTRY_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;
/// Absolute ceiling for a whole gzip/bzip2 wrapped archive after decompression.
pub(super) const MAX_PHAR_ARCHIVE_DECOMPRESSED_BYTES: usize = 64 * 1024 * 1024;

pub(super) static WRITE_STREAMS: OnceLock<Mutex<Vec<Option<WriteStream>>>> = OnceLock::new();
thread_local! {
    /// Result buffer holding the bytes of the most recent extract/list/read call,
    /// whose pointer [`publish_result`] hands to the caller. Per-thread rather than
    /// process-global for a lifetime reason: refilling it reallocates, freeing the
    /// bytes any pointer handed out of it still points at, so a shared buffer would
    /// let one thread's call invalidate a pointer another thread is still reading
    /// (`elephc-pdo` shipped that bug and it reached CI as garbage bytes).
    pub(super) static EXTRACT_BUFFER: std::cell::RefCell<Vec<u8>> =
        const { std::cell::RefCell::new(Vec::new()) };

    /// Password used to read and write traditional-PKWARE (ZipCrypto) encrypted ZIP
    /// entries, set through [`elephc_phar_set_zip_password`]; `None` until provided.
    /// When set, zip phars are written with their entries encrypted. Thread-local:
    /// it is set and consumed on the same (single) runtime thread, which also keeps
    /// parallel unit tests from clobbering each other's password state.
    pub(super) static ZIP_PASSWORD: std::cell::RefCell<Option<Vec<u8>>> =
        const { std::cell::RefCell::new(None) };

    /// `phar.require_hash` analog. PHP defaults this to 1, so opening a phar
    /// without a signature is rejected. `ELEPHC_PHAR_REQUIRE_HASH=0` (or
    /// [`set_require_hash`]) accepts unsigned archives. Thread-local so
    /// parallel unit tests do not clobber each other.
    pub(super) static REQUIRE_HASH: std::cell::Cell<bool> =
        std::cell::Cell::new(require_hash_from_env());
}

/// Reads `ELEPHC_PHAR_REQUIRE_HASH`, defaulting to PHP's `phar.require_hash=1`.
fn require_hash_from_env() -> bool {
    !matches!(
        std::env::var("ELEPHC_PHAR_REQUIRE_HASH")
            .map(|value| value.trim().to_ascii_lowercase())
            .as_deref(),
        Ok("0") | Ok("off") | Ok("false") | Ok("no")
    )
}

/// Returns whether this thread rejects unsigned phar archives.
pub(super) fn require_hash() -> bool {
    REQUIRE_HASH.with(std::cell::Cell::get)
}

/// Overrides the require-hash policy for this thread in tests.
#[cfg(test)]
pub(super) fn set_require_hash(require: bool) {
    REQUIRE_HASH.with(|cell| cell.set(require));
}

/// Whether a whole-archive parse needs every entry's payload, or reads what php answers from
/// the manifest alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PayloadReads {
    /// Every payload must read and decode: the archive is about to be rewritten, and an entry
    /// whose bytes do not read cannot be carried over.
    Required,
    /// An entry whose payload does not read or decode keeps an empty payload: listing, the
    /// stub, metadata and the signature, which php answers from the manifest while only that
    /// entry's read fails.
    Optional,
}

impl PayloadReads {
    /// Returns the decoded `payload`, or under [`PayloadReads::Optional`] an empty one in place
    /// of a payload that did not read; `None` refuses the archive.
    pub(super) fn settle(self, payload: Option<Vec<u8>>) -> Option<Vec<u8>> {
        match (payload, self) {
            (Some(payload), _) => Some(payload),
            (None, PayloadReads::Optional) => Some(Vec::new()),
            (None, PayloadReads::Required) => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PharCompression {
    None,
    Gzip,
    Bzip2,
}

#[derive(Clone)]
pub(super) struct ArchiveEntry {
    pub(super) name: Vec<u8>,
    pub(super) payload: Vec<u8>,
    pub(super) compression: PharCompression,
    /// PHP-`serialize()`d per-file metadata blob (empty when the entry has none).
    /// Stored in the native manifest's per-entry metadata field, a tar
    /// `.phar/.metadata/<path>/.metadata.bin` side entry, or a zip central-directory
    /// file comment, depending on the archive family.
    pub(super) metadata: Vec<u8>,
    /// Whether php keys this record as a directory: a ZIP name ending in `/`, or a native one
    /// from API 1.1.1. Its name keeps the trailing `/`; [`ArchiveEntry::key`] drops it. A tar
    /// directory record is not in the parsed entry list.
    pub(super) directory: bool,
}

impl ArchiveEntry {
    /// Returns the name php 8.5.10 keys this entry under in an archive of `format`: a directory
    /// loses its trailing `/`, except that the zip loader keeps a directory named `/` as it is,
    /// where the native loader keys it as the empty name (as [`NativeRecord::key`] does).
    pub(super) fn key(&self, format: ArchiveFormat) -> &[u8] {
        match (self.directory, format) {
            (false, _) => &self.name,
            (true, ArchiveFormat::Zip) => zip_loader_name(&self.name),
            (true, _) => self.name.strip_suffix(b"/").unwrap_or(&self.name),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum ArchiveFormat {
    NativePhar,
    Tar,
    Zip,
}

/// Internal entry name holding a tar/zip-based phar's executable stub.
pub(super) const PHAR_STUB_ENTRY: &[u8] = b".phar/stub.php";
/// Internal entry name holding a tar/zip-based phar's serialized global metadata.
pub(super) const PHAR_METADATA_ENTRY: &[u8] = b".phar/.metadata.bin";
/// Internal entry name holding a tar/zip-based phar's alias (the native format keeps it in the
/// manifest instead).
pub(super) const PHAR_ALIAS_ENTRY: &[u8] = b".phar/alias.txt";
/// Internal entry name holding a tar/zip-based phar's signature. Its payload is
/// `LE32(sig_flag) ++ LE32(sig_len) ++ signature`, and it is always the archive's
/// last entry so the signed range is everything that precedes it.
pub(super) const PHAR_SIGNATURE_ENTRY: &[u8] = b".phar/signature.bin";
/// Prefix of the tar side entry holding one file's serialized metadata. The full
/// name is `.phar/.metadata/<entry-path>/.metadata.bin` (matching php-src).
pub(super) const PHAR_FILE_METADATA_PREFIX: &[u8] = b".phar/.metadata/";
/// Suffix of the tar per-file metadata side entry (see [`PHAR_FILE_METADATA_PREFIX`]).
pub(super) const PHAR_FILE_METADATA_SUFFIX: &[u8] = b"/.metadata.bin";
/// Default native-PHAR stub emitted when no custom stub has been set.
pub(super) const PHAR_DEFAULT_STUB: &[u8] = b"<?php __HALT_COMPILER(); ?>\r\n";

/// A parsed archive plus its archive-level global metadata and stub.
///
/// `metadata` holds the PHP-`serialize()`d global metadata blob (empty when none);
/// `stub` holds the executable stub bytes (empty when none/default). Both are
/// preserved across read-modify-write cycles and re-emitted by [`build_archive`].
#[derive(Clone)]
pub(super) struct Archive {
    pub(super) entries: Vec<ArchiveEntry>,
    pub(super) format: ArchiveFormat,
    pub(super) metadata: Vec<u8>,
    pub(super) stub: Vec<u8>,
    /// Archive alias stored in the native manifest (empty when none). `new Phar($f, $flags,
    /// $alias)` records it so `phar://alias/...` resolves again when the archive is reopened.
    pub(super) alias: Vec<u8>,
    /// Signature flag declared by the source archive (native trailer or
    /// `.phar/signature.bin`), or `None` when unsigned. An implicit rebuild
    /// preserves it instead of downgrading SHA-256/512 to SHA-1 or stripping
    /// a tar/zip signature.
    pub(super) signature_flag: Option<u32>,
    /// `stat()` facts of every visible manifest entry (files and explicit directories), kept in
    /// manifest order. Only parsed archives carry them; archives built for writing leave it empty.
    pub(super) stats: Vec<EntryStat>,
    /// php's `phar->max_timestamp`: the newest-looking timestamp of a native manifest (computed
    /// with php's own comparison, see the native parser) and 0 for tar/zip archives, where php
    /// never fills it. It is the mtime of the archive's virtual directories.
    pub(super) max_timestamp: u32,
}

/// What `phar://` `stat()` reports about one manifest entry.
#[derive(Clone)]
pub(super) struct EntryStat {
    /// Entry name without a directory's trailing slash.
    pub(super) name: Vec<u8>,
    /// Uncompressed size (0 for a directory).
    pub(super) size: u64,
    /// Entry timestamp (seconds since the epoch).
    pub(super) timestamp: u32,
    /// Permission bits (`flags & 0x1ff`); directories carry `0x1ff` like php's `PHAR_ENT_PERM_DEF_DIR`.
    pub(super) perms: u32,
    pub(super) is_dir: bool,
}

/// Returns true for the reserved `.phar/*` control entries that phars hide from
/// their public entry listing (stub, metadata, alias, signature, per-file metadata).
pub(super) fn is_phar_control_entry(name: &[u8]) -> bool {
    name.starts_with(b".phar/")
}

pub(super) enum WriteStreamTarget {
    Entry { archive: Vec<u8>, entry: Vec<u8> },
    Url(Vec<u8>),
}

pub(super) struct WriteStream {
    pub(super) target: WriteStreamTarget,
    pub(super) payload: Vec<u8>,
}
