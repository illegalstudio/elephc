//! Purpose:
//! ZIP and ZIP64 central-directory parsing and entry payload decoding.
//!
//! Called from:
//! - Shared archive dispatch and ZIP extraction operations.
//!
//! Key details:
//! - Streaming descriptors, ZIP64 extras, deflate, and ZipCrypto are decoded here.

use super::*;

/// One central-directory record of a ZIP PHAR: the entry name, borrowed from the archive,
/// what decoding its local payload needs, its CRC-32, and whether its sizes came from a
/// ZIP64 extra (an elephc extension php's loader does not read).
pub(super) struct ZipRecord<'a> {
    pub(super) name: &'a [u8],
    pub(super) method: u16,
    pub(super) compressed_size: usize,
    pub(super) uncompressed_size: usize,
    pub(super) local_offset: usize,
    pub(super) encrypted: bool,
    pub(super) check_byte: u8,
    pub(super) crc32: u32,
    pub(super) zip64: bool,
}

/// Authenticates a ZIP PHAR and walks its central directory without decoding a payload, as
/// php's zip loader (`phar_parse_zipfile()`) does before an entry opens or its `url_stat`
/// answers. Like that loader it refuses the whole archive for an entry with an empty name, a
/// file entry whose local header is missing or names a different length, and, but for
/// `.phar/signature.bin`, which that loader takes before these checks, an entry compressed
/// with a method other than store, deflate or bzip2, an extra field its walk does not accept
/// ([`php_zip_extra_loads`]) or a comment past the end of the archive. Encrypted entries load:
/// ZipCrypto is an elephc extension, where php refuses them.
pub(super) fn zip_records<'a>(
    data: &'a [u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<Vec<ZipRecord<'a>>> {
    verify_zip_phar_signature(data, public_key, openssl_expected, require_hash)?;
    let (entry_count, central_dir_offset) = zip_eocd_info(data)?;
    let mut p = central_dir_offset;
    let mut records = Vec::new();
    for _ in 0..entry_count {
        if le32(data, p)? != 0x0201_4b50 {
            return None;
        }
        let method = le16(data, p + 10)?;
        let mut compressed_size = le32(data, p + 20)? as usize;
        let mut uncompressed_size = le32(data, p + 24)? as usize;
        let name_len = le16(data, p + 28)? as usize;
        let extra_len = le16(data, p + 30)? as usize;
        let entry_comment_len = le16(data, p + 32)? as usize;
        let mut local_offset = le32(data, p + 42)? as usize;
        let crc32 = le32(data, p + 16)?;
        let zip64 = compressed_size == u32::MAX as usize || uncompressed_size == u32::MAX as usize;
        if name_len == 0 {
            return None;
        }
        let name_start = p.checked_add(46)?;
        let name = data.get(name_start..name_start.checked_add(name_len)?)?;
        let extra_start = name_start.checked_add(name_len)?;
        apply_zip64_central_extra(
            data,
            extra_start,
            extra_len,
            &mut uncompressed_size,
            &mut compressed_size,
            &mut local_offset,
        )?;
        if name.last() != Some(&b'/') {
            let local = data.get(local_offset..local_offset.checked_add(30)?)?;
            if usize::from(u16::from_le_bytes([local[26], local[27]])) != name_len {
                return None;
            }
        }
        if zip_loader_name(name) != PHAR_SIGNATURE_ENTRY {
            let comment_start = extra_start.checked_add(extra_len)?;
            if !matches!(method, ZIP_METHOD_STORE | ZIP_METHOD_DEFLATE | ZIP_METHOD_BZIP2)
                || !php_zip_extra_loads(data, extra_start, extra_len)
                || data.get(comment_start..comment_start.checked_add(entry_comment_len)?).is_none()
            {
                return None;
            }
        }
        let (encrypted, check_byte) = zip_entry_crypto(data, p)?;
        records.push(ZipRecord {
            name,
            method,
            compressed_size,
            uncompressed_size,
            local_offset,
            encrypted,
            check_byte,
            crc32,
            zip64,
        });
        p = name_start
            .checked_add(name_len)?
            .checked_add(extra_len)?
            .checked_add(entry_comment_len)?;
    }
    Some(records)
}

/// A ZIP entry name as php's zip loader keys it: without the one trailing `/` of a directory
/// entry longer than one byte, so a `.phar/signature.bin/` or `.phar/stub.php/` directory is
/// the signature or stub entry to that loader.
pub(super) fn zip_loader_name(name: &[u8]) -> &[u8] {
    match name.split_last() {
        Some((b'/', rest)) if !rest.is_empty() => rest,
        _ => name,
    }
}

/// Walks a central-directory extra field as php's `phar_zip_process_extra()` does (php 8.5.10,
/// which bounds every field by what is left of the extra) and answers whether that walk
/// succeeds. Each field needs its four-byte header and its declared size inside the extra; a
/// `UT` field of at least five bytes has them read, and a `nu` field (whose size 10, an
/// omitted CRC-32, counts as 14) must hold the fourteen bytes php reads. A read past the end of
/// the archive fails, a skip does not.
fn php_zip_extra_loads(data: &[u8], start: usize, len: usize) -> bool {
    let in_file = |at: usize, count: usize| start + at + count <= data.len();
    let (mut at, mut left) = (0usize, len);
    while left > 0 {
        if left < 4 || !in_file(at, 4) {
            return false;
        }
        let header = start + at;
        let tag = &data[header..header + 2];
        let size = usize::from(u16::from_le_bytes([data[header + 2], data[header + 3]]));
        at += 4;
        left -= 4;
        if size > left {
            return false;
        }
        let field = if tag == b"nu" {
            let field = if size == 10 { 14 } else { size };
            if field < 14 || field > left || !in_file(at, 14) {
                return false;
            }
            field
        } else {
            if tag == b"UT" && size >= 5 && !in_file(at, 5) {
                return false;
            }
            size
        };
        at += field;
        left -= field;
    }
    true
}

/// Authenticates a ZIP PHAR and decodes only the requested entry after [`zip_records`]
/// accepted the whole central directory. As php's zip loader keys its manifest, the first
/// record a name means wins, a name ending in `/` is a directory that reads nothing, the
/// signature record is no entry, and other `.phar/` files read like any entry, as php's
/// stream wrapper reads them.
pub(super) fn parse_zip_entry_with_public_key(
    data: &[u8],
    entry: &[u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<Vec<u8>> {
    let records = zip_records(data, public_key, openssl_expected, require_hash)?;
    let record = records
        .iter()
        .filter(|record| zip_loader_name(record.name) != PHAR_SIGNATURE_ENTRY)
        .find(|record| zip_loader_name(record.name) == entry)?;
    if record.name.len() != entry.len() || !zip_local_header_matches(data, record) {
        return None;
    }
    let payload = decode_zip_local_entry(
        data,
        record.local_offset,
        record.method,
        record.compressed_size,
        record.uncompressed_size,
        record.encrypted,
        record.check_byte,
    )?;
    // php's first read of a zip entry checks the CRC-32 of its bytes (`phar_postprocess_file()`).
    (crc32(&payload) == record.crc32).then_some(payload)
}

/// Checks a file entry's local header against its central record before its first read, as
/// php's `phar_postprocess_file()` does for a zip entry: the name length, CRC-32 and both
/// sizes must agree, taken from the data descriptor when the local header's bit 3 defers them
/// (sixteen bytes past the payload, with or without the `PK\x07\x08` signature). A ZIP64
/// entry (an elephc extension) compares only its CRC-32, its sizes living in extras php does
/// not read.
fn zip_local_header_matches(data: &[u8], record: &ZipRecord<'_>) -> bool {
    let local = record.local_offset;
    let field = |at: usize| le32(data, local + at);
    let (Some(flags), Some(name_len), Some(extra_len)) =
        (le16(data, local + 6), le16(data, local + 26), le16(data, local + 28))
    else {
        return false;
    };
    let mut sizes = [field(14), field(18), field(22)];
    if flags & 0x8 != 0 {
        let descriptor = local + 30 + usize::from(name_len) + usize::from(extra_len) + record.compressed_size;
        let Some(descriptor) = data.get(descriptor..descriptor + 16) else {
            return false;
        };
        let values = if descriptor.starts_with(b"PK") { &descriptor[4..16] } else { &descriptor[..12] };
        sizes = [le32(values, 0), le32(values, 4), le32(values, 8)];
    }
    let [Some(crc), Some(compressed), Some(uncompressed)] = sizes else {
        return false;
    };
    usize::from(name_len) == record.name.len()
        && crc == record.crc32
        && (record.zip64
            || (compressed as usize == record.compressed_size && uncompressed as usize == record.uncompressed_size))
}

/// Parses a zip-based phar into entries plus its global metadata and stub.
///
/// Global metadata is read from the EOCD archive comment; the reserved
/// `.phar/stub.php` entry becomes the stub and other `.phar/*` control entries are
/// hidden from the entry listing.
#[cfg(test)]
pub(super) fn parse_zip_archive(data: &[u8]) -> Option<Archive> {
    parse_zip_archive_with_public_key(data, None, false, false, PayloadReads::Required)
}

/// Parses a zip-based PHAR and authenticates an OpenSSL signature with `public_key`, after
/// [`zip_records`] loaded it as php's zip loader does. Like that loader it reads no local
/// header for a directory record, which keeps no contents, and does not decode the signature
/// record, whose bytes it takes raw whatever method the record names. A record whose payload
/// does not read or decode refuses the archive under [`PayloadReads::Required`] and keeps an
/// empty payload under [`PayloadReads::Optional`], as php's loader reads no payload.
pub(super) fn parse_zip_archive_with_public_key(
    data: &[u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
    reads: PayloadReads,
) -> Option<Archive> {
    zip_records(data, public_key, openssl_expected, require_hash)?;
    let eocd = find_zip_eocd(data)?;
    let (entry_count, central_dir_offset) = zip_eocd_info(data)?;
    let comment_len = le16(data, eocd + 20)? as usize;
    let comment_start = eocd.checked_add(22)?;
    let metadata = data
        .get(comment_start..comment_start.checked_add(comment_len)?)?
        .to_vec();
    let mut entries = Vec::with_capacity(entry_count.min(1 << 16));
    let mut stats = Vec::new();
    let mut stub = Vec::new();
    let mut alias = Vec::new();
    let mut p = central_dir_offset;
    for _ in 0..entry_count {
        if le32(data, p)? != 0x0201_4b50 {
            return None;
        }
        // A data-descriptor entry (general-purpose flag bit 3) carries zeroed
        // CRC/sizes in its local header and the real values in the central
        // directory we are already reading here, so it needs no special handling
        // beyond trusting these central-directory sizes.
        let method = le16(data, p + 10)?;
        let mut compressed_size = le32(data, p + 20)? as usize;
        let mut uncompressed_size = le32(data, p + 24)? as usize;
        let name_len = le16(data, p + 28)? as usize;
        let extra_len = le16(data, p + 30)? as usize;
        let entry_comment_len = le16(data, p + 32)? as usize;
        let mut local_offset = le32(data, p + 42)? as usize;
        let name_start = p + 46;
        let name = data.get(name_start..name_start.checked_add(name_len)?)?;
        if zip_loader_name(name) == PHAR_SIGNATURE_ENTRY {
            // php's loader reads the signature raw, before its method checks, and
            // [`zip_records`] has verified it: it is no entry, and its method can be any.
            p = name_start
                .checked_add(name_len)?
                .checked_add(extra_len)?
                .checked_add(entry_comment_len)?;
            continue;
        }
        // ZIP64: sentinel size/offset fields defer to the central record's extra.
        apply_zip64_central_extra(
            data,
            name_start.checked_add(name_len)?,
            extra_len,
            &mut uncompressed_size,
            &mut compressed_size,
            &mut local_offset,
        )?;
        let (encrypted, check_byte) = zip_entry_crypto(data, p)?;
        let directory = name.last() == Some(&b'/');
        let payload = if directory && zip_loader_name(name) == PHAR_STUB_ENTRY {
            // php's `getStub()` reads a `.phar/stub.php/` directory record's stub where its
            // loader places a directory's payload, which can start before the written bytes.
            let payload = php_zip_payload_offset(data, local_offset, name, extra_len).and_then(|start| {
                decode_zip_payload(data, start, method, compressed_size, uncompressed_size, encrypted, check_byte)
            });
            reads.settle(payload)?
        } else if directory {
            // php's loader reads no local header for a directory record, nor any contents.
            Vec::new()
        } else {
            reads.settle(decode_zip_local_entry(
                data,
                local_offset,
                method,
                compressed_size,
                uncompressed_size,
                encrypted,
                check_byte,
            ))?
        };
        let comment_start = name_start.checked_add(name_len)?.checked_add(extra_len)?;
        if zip_loader_name(name) == PHAR_STUB_ENTRY {
            stub = payload;
        } else if name == PHAR_ALIAS_ENTRY {
            alias = payload;
        } else if !is_phar_control_entry(name) {
            let is_dir = name.last() == Some(&b'/');
            stats.push(EntryStat {
                name: if is_dir { name[..name.len() - 1].to_vec() } else { name.to_vec() },
                size: if is_dir { 0 } else { uncompressed_size as u64 },
                timestamp: zip_dos_to_unix(le16(data, p + 12)?, le16(data, p + 14)?),
                // php gives every zip entry the default file permissions unless a unix
                // extra field says otherwise; a directory gets the default directory ones.
                perms: if is_dir { 0x1ff } else { 0x1b6 },
                is_dir,
            });
            // php's loader takes a bzip2 (method 12) record that elephc does not decode
            // (#2969); listing it needs no compression the zip writer emits.
            let compression = match zip_compression_from_method(method) {
                Some(compression) => compression,
                None if reads == PayloadReads::Optional && method == ZIP_METHOD_BZIP2 => {
                    PharCompression::Bzip2
                }
                None => return None,
            };
            // Per-file metadata rides in the central-directory file comment.
            let entry_metadata = data
                .get(comment_start..comment_start.checked_add(entry_comment_len)?)?
                .to_vec();
            entries.push(ArchiveEntry {
                name: name.to_vec(),
                payload,
                compression,
                metadata: entry_metadata,
                directory,
            });
        }
        p = comment_start.checked_add(entry_comment_len)?;
    }
    Some(Archive {
        entries,
        format: ArchiveFormat::Zip,
        metadata,
        stub,
        alias,
        signature_flag: read_zip_signature(data)
            .and_then(|payload| parse_signature_bin(&payload).map(|(flag, _)| flag)),
        stats,
        max_timestamp: 0,
    })
}

/// Maps supported ZIP methods to the bridge's compression representation.
pub(super) fn zip_compression_from_method(method: u16) -> Option<PharCompression> {
    match method {
        ZIP_METHOD_STORE => Some(PharCompression::None),
        ZIP_METHOD_DEFLATE => Some(PharCompression::Gzip),
        _ => None,
    }
}

/// The names of the central-directory records of `data`, read as libzip reads them for php's
/// `zip://` wrapper: from the end record, at the offsets it gives, whatever the entries'
/// methods or a phar signature policy. `None` when there is no end record, it names another
/// disk or two entry counts, a record is not where the directory says (a zip moved behind a
/// prefix without its offsets, a tar, a native phar, a gzip or bzip2 wrapper), or the records
/// do not fill the directory exactly: one whose name, extra field or comment runs past the
/// directory's end, a directory that ends past the end record, or bytes left after the last
/// record (libzip's `ZIP_ER_INCONS`).
pub(super) fn zip_central_names(data: &[u8]) -> Option<Vec<&[u8]>> {
    let (entry_count, mut p, end) = zip_central_directory(data)?;
    let mut names = Vec::new();
    for _ in 0..entry_count {
        let name_start = p.checked_add(46)?;
        if name_start > end || le32(data, p)? != 0x0201_4b50 {
            return None;
        }
        let name_len = le16(data, p + 28)? as usize;
        let extra_len = le16(data, p + 30)? as usize;
        let comment_len = le16(data, p + 32)? as usize;
        let name_end = name_start.checked_add(name_len)?;
        let record_end = name_end.checked_add(extra_len)?.checked_add(comment_len)?;
        if record_end > end {
            return None;
        }
        names.push(data.get(name_start..name_end)?);
        p = record_end;
    }
    (p == end).then_some(names)
}

/// The central directory of `data` as libzip bounds it: `(entry count, start, end)`, with the
/// size from the ZIP64 end record when the regular one defers to it, as [`zip_eocd_info`] takes
/// the count and the offset. `None` when the directory ends past the end record it is read
/// from (the ZIP64 one, when used), so every record that fits it lies in the file.
fn zip_central_directory(data: &[u8]) -> Option<(usize, usize, usize)> {
    let (entry_count, start) = zip_eocd_info(data)?;
    let eocd = find_zip_eocd(data)?;
    let mut size = le32(data, eocd + 12)? as usize;
    let mut limit = eocd;
    let deferred = le16(data, eocd + 10)? == ZIP16_SENTINEL
        || size as u32 == ZIP32_SENTINEL
        || le32(data, eocd + 16)? == ZIP32_SENTINEL;
    if let Some(eocd64) = deferred.then(|| zip64_eocd_offset(data, eocd)).flatten() {
        size = le64(data, eocd64 + 40)? as usize;
        limit = eocd64;
    }
    let end = start.checked_add(size)?;
    (end <= limit).then_some((entry_count, start, end))
}

/// Finds the ZIP end-of-central-directory record as php's `phar_find_eocd()` does: the last
/// `PK\x05\x06` signature in the final 65558 bytes whose archive comment ends exactly at the
/// end of the data.
pub(super) fn find_zip_eocd(data: &[u8]) -> Option<usize> {
    if data.len() < 22 {
        return None;
    }
    let start = data.len().saturating_sub(22 + 65_536);
    (start..=data.len() - 22).rev().find(|&i| {
        data.get(i..i + 4) == Some(&[0x50, 0x4b, 0x05, 0x06])
            && le16(data, i + 20).is_some_and(|comment| i + 22 + usize::from(comment) == data.len())
    })
}

/// Returns a ZIP archive's `(total entry count, central-directory offset)`,
/// transparently following the ZIP64 EOCD record when the regular EOCD uses
/// sentinels for an entry count, central-directory size, or offset that overflows
/// its 32-/16-bit field. Like php's zip loader it refuses an archive whose end record
/// names another disk or two different entry counts.
pub(super) fn zip_eocd_info(data: &[u8]) -> Option<(usize, usize)> {
    let eocd = find_zip_eocd(data)?;
    // php refuses an archive split over several disks and one whose two entry counts differ.
    if le16(data, eocd + 4)? != 0 || le16(data, eocd + 6)? != 0 || le16(data, eocd + 8)? != le16(data, eocd + 10)? {
        return None;
    }
    let mut entry_count = le16(data, eocd + 10)? as usize;
    let cd_size = le32(data, eocd + 12)?;
    let mut cd_offset = le32(data, eocd + 16)? as usize;
    let needs_zip64 = le16(data, eocd + 10)? == ZIP16_SENTINEL
        || cd_size == ZIP32_SENTINEL
        || cd_offset as u32 == ZIP32_SENTINEL;
    if needs_zip64 {
        if let Some((count, offset)) = read_zip64_eocd(data, eocd) {
            entry_count = count;
            cd_offset = offset;
        }
    }
    Some((entry_count, cd_offset))
}

/// Reads the ZIP64 end-of-central-directory record (located via the 20-byte
/// locator immediately before the regular EOCD), returning its 64-bit total entry
/// count and central-directory offset.
pub(super) fn read_zip64_eocd(data: &[u8], eocd: usize) -> Option<(usize, usize)> {
    let eocd64 = zip64_eocd_offset(data, eocd)?;
    let total_entries = le64(data, eocd64 + 32)? as usize;
    let cd_offset = le64(data, eocd64 + 48)? as usize;
    Some((total_entries, cd_offset))
}

/// The offset of the ZIP64 end-of-central-directory record the 20-byte locator just before the
/// regular end record at `eocd` points to, when both signatures are where they should be.
fn zip64_eocd_offset(data: &[u8], eocd: usize) -> Option<usize> {
    let locator = eocd.checked_sub(20)?;
    if le32(data, locator)? != 0x0706_4b50 {
        return None;
    }
    let eocd64 = le64(data, locator + 8)? as usize;
    (le32(data, eocd64)? == 0x0606_4b50).then_some(eocd64)
}

/// Overrides any sentinel (`0xFFFFFFFF`) compressed size, uncompressed size, or
/// local-header offset of a ZIP central record with the 64-bit value from its
/// ZIP64 extra field (tag 0x0001). The extra field lists only the overflowed
/// fields, in the fixed order: original size, compressed size, header offset.
pub(super) fn apply_zip64_central_extra(
    data: &[u8],
    extra_start: usize,
    extra_len: usize,
    uncompressed: &mut usize,
    compressed: &mut usize,
    local_offset: &mut usize,
) -> Option<()> {
    let end = extra_start.checked_add(extra_len)?;
    let mut p = extra_start;
    while p.checked_add(4)? <= end {
        let tag = le16(data, p)?;
        let size = le16(data, p + 2)? as usize;
        let body = p + 4;
        if tag == ZIP64_EXTRA_TAG {
            let mut q = body;
            if *uncompressed as u32 == ZIP32_SENTINEL {
                *uncompressed = le64(data, q)? as usize;
                q += 8;
            }
            if *compressed as u32 == ZIP32_SENTINEL {
                *compressed = le64(data, q)? as usize;
                q += 8;
            }
            if *local_offset as u32 == ZIP32_SENTINEL {
                *local_offset = le64(data, q)? as usize;
            }
            return Some(());
        }
        p = body.checked_add(size)?;
    }
    Some(())
}

/// Reads a ZIP central record's encryption state: whether the entry is ZipCrypto
/// encrypted (flag bit 0) and the password check byte (the high byte of the mod
/// time for data-descriptor entries, otherwise of the CRC).
pub(super) fn zip_entry_crypto(data: &[u8], central_off: usize) -> Option<(bool, u8)> {
    let flags = le16(data, central_off + 8)?;
    let encrypted = flags & ZIP_FLAG_ENCRYPTED != 0;
    let check_byte = if flags & ZIP_FLAG_DATA_DESCRIPTOR != 0 {
        (le16(data, central_off + 12)? >> 8) as u8
    } else {
        (le32(data, central_off + 16)? >> 24) as u8
    };
    Some((encrypted, check_byte))
}

/// Returns where php 8.5.10's zip loader (`phar_parse_zipfile()`) starts a record's payload.
/// A file record's starts past its local header, name and local extra. A directory record's
/// (a name ending in `/`) comes from the central record alone: past the 30-byte local header,
/// the name without its trailing `/` (when longer than one byte) and the central extra, so it
/// can start before the bytes written for the record.
pub(super) fn php_zip_payload_offset(
    data: &[u8],
    local_offset: usize,
    name: &[u8],
    central_extra_len: usize,
) -> Option<usize> {
    let header_end = local_offset.checked_add(30)?;
    if name.last() == Some(&b'/') {
        return header_end.checked_add(zip_loader_name(name).len())?.checked_add(central_extra_len);
    }
    let local_extra_len = le16(data, local_offset.checked_add(28)?)? as usize;
    header_end.checked_add(name.len())?.checked_add(local_extra_len)
}

/// Decodes a ZIP local file payload using sizes from its central directory.
///
/// `encrypted` marks a traditional-PKWARE (ZipCrypto) entry; `check_byte` is the
/// expected last byte of its 12-byte encryption header used to reject a wrong
/// password. Encrypted entries require a password set via
/// [`elephc_phar_set_zip_password`]; without one (or with the wrong one) they
/// return `None`.
pub(super) fn decode_zip_local_entry(
    data: &[u8],
    local_offset: usize,
    method: u16,
    compressed_size: usize,
    uncompressed_size: usize,
    encrypted: bool,
    check_byte: u8,
) -> Option<Vec<u8>> {
    if le32(data, local_offset)? != 0x0403_4b50 {
        return None;
    }
    let local_name_len = le16(data, local_offset + 26)? as usize;
    let local_extra_len = le16(data, local_offset + 28)? as usize;
    let payload_start = local_offset
        .checked_add(30)?
        .checked_add(local_name_len)?
        .checked_add(local_extra_len)?;
    decode_zip_payload(data, payload_start, method, compressed_size, uncompressed_size, encrypted, check_byte)
}

/// Decodes the ZIP payload that starts at `payload_start` (its `compressed_size` stored bytes,
/// decrypted and inflated as [`decode_zip_local_entry`] describes), refusing one that does not
/// come to `uncompressed_size` bytes.
pub(super) fn decode_zip_payload(
    data: &[u8],
    payload_start: usize,
    method: u16,
    compressed_size: usize,
    uncompressed_size: usize,
    encrypted: bool,
    check_byte: u8,
) -> Option<Vec<u8>> {
    if uncompressed_size > MAX_PHAR_ENTRY_DECOMPRESSED_BYTES {
        return None;
    }
    let stored = data.get(payload_start..payload_start.checked_add(compressed_size)?)?;
    // Traditional ZipCrypto entries carry a 12-byte encryption header that the
    // password-derived keystream removes before the (optionally deflated) payload.
    let decrypted;
    let body: &[u8] = if encrypted {
        let password = current_zip_password()?;
        decrypted = zipcrypto_decrypt(&password, stored, check_byte)?;
        &decrypted
    } else {
        stored
    };
    match method {
        ZIP_METHOD_STORE => (body.len() == uncompressed_size).then(|| body.to_vec()),
        ZIP_METHOD_DEFLATE => {
            if uncompressed_size > body.len().checked_mul(MAX_PHAR_DECOMPRESSION_RATIO)? {
                return None;
            }
            let mut out = Vec::new();
            let decoder = flate2::read::DeflateDecoder::new(body);
            decoder
                .take(u64::try_from(uncompressed_size.checked_add(1)?).ok()?)
                .read_to_end(&mut out)
                .ok()?;
            (out.len() == uncompressed_size).then_some(out)
        }
        _ => None,
    }
}

/// `struct tm` as laid out by the 64-bit macOS and glibc/musl C libraries.
#[repr(C)]
struct CTm {
    tm_sec: i32,
    tm_min: i32,
    tm_hour: i32,
    tm_mday: i32,
    tm_mon: i32,
    tm_year: i32,
    tm_wday: i32,
    tm_yday: i32,
    tm_isdst: i32,
    tm_gmtoff: i64,
    tm_zone: *const u8,
}

extern "C" {
    fn localtime_r(time: *const i64, out: *mut CTm) -> *mut CTm;
    fn mktime(tm: *mut CTm) -> i64;
}

/// Converts a ZIP DOS time/date pair to a unix timestamp the way php's `phar_zip_d2u_time` does:
/// the fields overwrite the broken-down *current* local time (so its DST flag is the one in
/// force today) before `mktime()` resolves it.
pub(super) fn zip_dos_to_unix(dos_time: u16, dos_date: u16) -> u32 {
    let (time, date) = (i32::from(dos_time), i32::from(dos_date));
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|elapsed| elapsed.as_secs() as i64)
        .unwrap_or(0);
    let mut tm = CTm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 0,
        tm_mday: 0,
        tm_mon: 0,
        tm_year: 0,
        tm_wday: 0,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null(),
    };
    // SAFETY: both pointers refer to live, properly laid out values for the duration of the calls.
    unsafe {
        if localtime_r(&now, &mut tm).is_null() {
            return 0;
        }
        tm.tm_year = ((date >> 9) & 127) + 1980 - 1900;
        tm.tm_mon = ((date >> 5) & 15) - 1;
        tm.tm_mday = date & 31;
        tm.tm_hour = (time >> 11) & 31;
        tm.tm_min = (time >> 5) & 63;
        tm.tm_sec = (time << 1) & 62;
        u32::try_from(mktime(&mut tm)).unwrap_or(0)
    }
}
