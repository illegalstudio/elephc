//! Purpose:
//! Loads a native PHAR's manifest the way php 8.5.10's `phar_open_from_fp()` and
//! `phar_parse_pharfile()` do, without decoding an entry.
//!
//! Called from:
//! - `crate::native` (entry reads and the whole-archive parse), `crate::archive_api`
//!   (`url_stat`, `offsetExists` and constructor validation) and `crate::signature`.
//!
//! Key details:
//! - Every manifest read stays inside the declared manifest length, and each refusal php's
//!   loader applies (an old API version, an invalid alias, a truncated record, an empty name,
//!   an uncompressed entry whose sizes differ) refuses the archive. A manifest without
//!   entries reads as an empty archive, as php reads one it just wrote.
//! - An entry's stored bytes are not required at load: php reads them only when the entry
//!   opens, so an entry past the end of the file fails alone.

use super::*;

/// php's `MANIFEST_FIXED_LEN`: the entry count, API version, flags, alias length and global
/// metadata length every manifest starts with.
const NATIVE_MANIFEST_FIXED_LEN: usize = 18;
/// php refuses a manifest longer than 100 MiB before reading it.
const NATIVE_MANIFEST_MAX_LEN: usize = 100 * 1024 * 1024;
/// php's `PHAR_API_VER_MASK`: the API version without its unused lowest nibble.
const PHAR_API_VER_MASK: u16 = 0xFFF0;
/// php's `PHAR_API_MIN_READ`: the oldest API version php's loader reads.
const PHAR_API_MIN_READ: u16 = 0x1000;
/// php's `PHAR_API_MIN_DIR`: from this API version a name ending in `/` is a directory.
const PHAR_API_MIN_DIR: u16 = 0x1110;
/// php's `PHAR_ENT_COMPRESSION_MASK`: the per-entry compression bits.
const PHAR_ENT_COMPRESSION_MASK: u32 = 0x0000_F000;

/// A native PHAR manifest as php's loader keeps it: where it starts (the stub is every byte
/// before), its alias, its global metadata, its records in manifest order, and whether the
/// archive is signed (its trailer then authenticated).
pub(super) struct NativeManifest<'a> {
    pub(super) manifest_start: usize,
    /// The alias stored in the manifest (empty when none), validated as php validates it.
    pub(super) alias: &'a [u8],
    pub(super) metadata: &'a [u8],
    pub(super) records: Vec<NativeRecord<'a>>,
    pub(super) signed: bool,
}

/// One record of a native PHAR manifest: the name as stored (a directory's trailing `/`
/// included), whether php takes it for a directory, its stored bytes (cut at the end of the
/// file, `complete` telling whether all of them are there), the flags, uncompressed size and
/// timestamp its payload and `stat()` answer reads with, its CRC-32, whether php takes that
/// CRC as already checked (a signed archive), and its metadata. The slices borrow the archive.
pub(super) struct NativeRecord<'a> {
    pub(super) name: &'a [u8],
    pub(super) directory: bool,
    pub(super) stored: &'a [u8],
    pub(super) complete: bool,
    pub(super) flags: u32,
    pub(super) uncompressed: usize,
    /// The record's timestamp, what `stat()` reports as the entry's mtime.
    pub(super) timestamp: u32,
    pub(super) crc32: u32,
    pub(super) crc_checked: bool,
    pub(super) metadata: &'a [u8],
}

impl NativeRecord<'_> {
    /// Returns the name php keys this record under: a directory loses its trailing `/`.
    pub(super) fn key(&self) -> &[u8] {
        if self.directory {
            &self.name[..self.name.len() - 1]
        } else {
            self.name
        }
    }
}

/// Reads a manifest field by field and refuses any read past the manifest's declared end,
/// as php's `SAFE_PHAR_GET_32()` and length checks do.
struct ManifestCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ManifestCursor<'a> {
    /// Takes the next `len` bytes, or `None` when fewer remain in the manifest.
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(len)?;
        let bytes = self.bytes.get(self.pos..end)?;
        self.pos = end;
        Some(bytes)
    }

    /// Takes the next little-endian 32-bit word, or `None` when fewer than four bytes remain.
    fn u32(&mut self) -> Option<u32> {
        let bytes = self.take(4)?;
        Some(u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    /// Returns how many manifest bytes are left to read.
    fn remaining(&self) -> usize {
        self.bytes.len() - self.pos
    }
}

/// Locates the native manifest after the stub as php's loader does: past the first
/// `__HALT_COMPILER();`, matched in any case (`php_memnistr()`), and past a ` ?>` or `\n?>`
/// right after it with the `\r\n` or `\n` that may follow. Fewer than three bytes after the
/// token, nothing after the `?>`, or a `\r` there without its `\n` is refused, as php refuses
/// the archive ("truncated manifest at stub end").
///
/// The loader, the whole-archive parse and the signers share this offset, so they never
/// disagree about where the manifest begins.
pub(super) fn native_manifest_start(data: &[u8]) -> Option<usize> {
    let halt = b"__HALT_COMPILER();";
    let halt_idx = data
        .windows(halt.len())
        .position(|window| window.eq_ignore_ascii_case(halt))?;
    let mut p = halt_idx + halt.len();
    let head = data.get(p..p.checked_add(3)?)?;
    if matches!(head[0], b' ' | b'\n') && head[1] == b'?' && head[2] == b'>' {
        p += 3;
        match *data.get(p)? {
            b'\r' => {
                if data.get(p + 1) != Some(&b'\n') {
                    return None;
                }
                p += 2;
            }
            b'\n' => p += 1,
            _ => {}
        }
    }
    Some(p)
}

/// Reports whether php's `phar_validate_alias()` accepts a stored alias: none of `/`, `\`,
/// `:`, `;`, `\n` or `\r` in it.
fn php_valid_alias(alias: &[u8]) -> bool {
    !alias.iter().any(|byte| matches!(byte, b'/' | b'\\' | b':' | b';' | b'\n' | b'\r'))
}

/// Authenticates a native PHAR and walks its manifest as php's `phar_parse_pharfile()` does,
/// without decoding any payload: what php loads before an entry opens or its `url_stat`
/// answers. `openssl_expected` reports the adjacent `<archive>.pubkey` sidecar and
/// `require_hash` mirrors `phar.require_hash`, as [`verify_native_phar_signature`] reads them.
///
/// The archive is refused when php refuses it: a manifest longer than 100 MiB, shorter than
/// its fixed fields or than its declared length; an API version below 1.0.0; an
/// alias php does not accept; more entries than the manifest can hold; a record that does not
/// fit in the manifest, has an empty name, or is uncompressed with sizes that differ. From API
/// 1.1.1 a name ending in `/` is a directory. Stored-data extents are not checked here.
pub(super) fn native_manifest<'a>(
    data: &'a [u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<NativeManifest<'a>> {
    let manifest_start = native_manifest_start(data)?;
    let manifest_len = le32(data, manifest_start)? as usize;
    if !(NATIVE_MANIFEST_FIXED_LEN..=NATIVE_MANIFEST_MAX_LEN).contains(&manifest_len) {
        return None;
    }
    let body_start = manifest_start.checked_add(4)?;
    let data_section = body_start.checked_add(manifest_len)?;
    let mut manifest = ManifestCursor { bytes: data.get(body_start..data_section)?, pos: 0 };

    // php refuses a manifest without entries ("Phars must have at least 1 entry") once it
    // rereads the archive, but keeps one it just wrote in memory; elephc rereads the file for
    // every operation, and writes one itself (a stub set first, the last entry deleted), so
    // it reads such a manifest as an empty archive.
    let count = usize::try_from(manifest.u32()?).ok()?;
    // The API version is stored big-endian; its lowest nibble is unused.
    let api = manifest.take(2)?;
    let api = u16::from_be_bytes([api[0], api[1]]) & PHAR_API_VER_MASK;
    if api < PHAR_API_MIN_READ {
        return None;
    }
    let signed = manifest.u32()? & PHAR_HDR_SIGNATURE != 0;
    verify_native_phar_signature(data, signed, public_key, openssl_expected, require_hash)?;
    let alias_len = manifest.u32()? as usize;
    let alias = manifest.take(alias_len)?;
    if !php_valid_alias(alias) {
        return None;
    }
    // php's "too many manifest entries for size of manifest": 21 bytes an entry at least.
    if count > (manifest_len - NATIVE_MANIFEST_FIXED_LEN).checked_sub(alias_len)? / 21 {
        return None;
    }
    let metadata_len = manifest.u32()? as usize;
    let metadata = manifest.take(metadata_len)?;

    let mut offset = data_section;
    let mut records = Vec::new();
    for _ in 0..count {
        // A name length, the name, five 32-bit fields and a metadata length must fit.
        if manifest.remaining() < 28 {
            return None;
        }
        let name_len = manifest.u32()? as usize;
        // php's `phar_parse_pharfile()`: "zero-length filename encountered".
        if name_len == 0 || name_len > manifest.remaining() - 24 {
            return None;
        }
        let name = manifest.take(name_len)?;
        let directory = api >= PHAR_API_MIN_DIR && name.ends_with(b"/");
        let uncompressed = manifest.u32()? as usize;
        let timestamp = manifest.u32()?;
        let compressed = manifest.u32()? as usize;
        let crc32 = manifest.u32()?;
        let flags = manifest.u32()?;
        let entry_metadata_len = manifest.u32()? as usize;
        let entry_metadata = manifest.take(entry_metadata_len)?;
        match flags & PHAR_ENT_COMPRESSION_MASK {
            PHAR_FLAG_GZIP | PHAR_FLAG_BZIP2 => {}
            _ if uncompressed != compressed => return None,
            _ => {}
        }
        let end = offset.checked_add(compressed)?;
        records.push(NativeRecord {
            name,
            directory,
            stored: &data[offset.min(data.len())..end.min(data.len())],
            complete: end <= data.len(),
            flags,
            uncompressed,
            timestamp,
            crc32,
            crc_checked: signed,
            metadata: entry_metadata,
        });
        offset = end;
    }
    Some(NativeManifest { manifest_start, alias, metadata, records, signed })
}
