//! Purpose:
//! Native PHAR manifest parsing, entry mutation, metadata, and archive emission.
//!
//! Called from:
//! - Shared archive dispatch and Rust-facing PHAR operations.
//!
//! Key details:
//! - Per-entry compression and metadata are preserved across rebuilds.

use super::*;

/// Parses a native PHAR archive into entries plus its global metadata and stub.
///
/// The stub is the byte prefix up to and including the `__HALT_COMPILER();` marker
/// (and any trailing ` ?>\r\n`); the global metadata is the manifest's metadata field.
#[cfg(test)]
pub(super) fn parse_native_phar_archive(data: &[u8]) -> Option<Archive> {
    parse_native_phar_archive_with_public_key(data, None, false, false, PayloadReads::Required)
}

/// Parses a native PHAR and authenticates an OpenSSL trailer with `public_key`: the manifest
/// as php's loader reads it ([`native_manifest`]), then every entry's payload decoded.
///
/// `openssl_expected` reports the adjacent `<archive>.pubkey` sidecar; when set,
/// a keyless hash signature is rejected instead of trusted. `require_hash`
/// mirrors `phar.require_hash`: when true, an unsigned archive is rejected. Only the first
/// record of a name ([`NativeRecord::key`]) is kept, as php's manifest keeps it. An entry
/// whose stored bytes run past the end of the file or do not decode refuses the archive under
/// [`PayloadReads::Required`] and keeps an empty payload under [`PayloadReads::Optional`].
/// The manifest's alias and every record's `stat()` facts (with php's own running min/max
/// timestamp for the archive's virtual directories) are carried into the archive.
pub(super) fn parse_native_phar_archive_with_public_key(
    data: &[u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
    reads: PayloadReads,
) -> Option<Archive> {
    let manifest = native_manifest(data, public_key, openssl_expected, require_hash)?;
    let mut keys = std::collections::HashSet::new();
    let mut entries = Vec::new();
    let mut stats = Vec::new();
    let mut min_timestamp = 0u32;
    let mut max_timestamp = 0u32;
    for record in &manifest.records {
        // php's own running min/max (a `min` update skips the `max` test), kept verbatim so a
        // virtual directory reports the same mtime php does.
        if stats.is_empty() {
            min_timestamp = record.timestamp;
            max_timestamp = record.timestamp;
        } else if min_timestamp > record.timestamp {
            min_timestamp = record.timestamp;
        } else if max_timestamp < record.timestamp {
            max_timestamp = record.timestamp;
        }
        stats.push(EntryStat {
            name: record.key().to_vec(),
            size: if record.directory { 0 } else { record.uncompressed as u64 },
            timestamp: record.timestamp,
            perms: if record.directory { 0x1ff } else { record.flags & 0x1ff },
            is_dir: record.directory,
        });
        // php's `zend_hash_add_mem()` drops a later record of a name already in the manifest.
        if !keys.insert(record.key()) {
            continue;
        }
        let payload = record
            .complete
            .then(|| decode_phar_payload(record.stored, record.flags, record.uncompressed))
            .flatten();
        entries.push(ArchiveEntry {
            name: record.name.to_vec(),
            payload: reads.settle(payload)?,
            compression: phar_compression_from_flags(record.flags),
            metadata: record.metadata.to_vec(),
            directory: record.directory,
        });
    }
    Some(Archive {
        entries,
        format: ArchiveFormat::NativePhar,
        metadata: manifest.metadata.to_vec(),
        stub: data.get(..manifest.manifest_start)?.to_vec(),
        alias: manifest.alias.to_vec(),
        signature_flag: if manifest.signed {
            Some(le32(data, data.len().checked_sub(8)?)?)
        } else {
            None
        },
        stats,
        max_timestamp,
    })
}

/// Authenticates a native PHAR and walks its manifest ([`native_manifest`]) without decoding
/// any payload: what php loads before an entry opens or its `url_stat` answers.
pub(super) fn native_phar_records<'a>(
    data: &'a [u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<Vec<NativeRecord<'a>>> {
    native_manifest(data, public_key, openssl_expected, require_hash).map(|manifest| manifest.records)
}

/// Authenticates and scans a native PHAR while decoding only `entry`, the first record php
/// keys under that name ([`NativeRecord::key`]), after [`native_manifest`] validated the whole
/// manifest. A directory does not read. An entry whose stored bytes run past the end of the
/// file reads, as php reads it, up to that end when it is uncompressed (its CRC-32 then fails
/// unless the archive is signed), and not at all when it is compressed.
pub(super) fn parse_native_phar_entry_with_public_key(
    data: &[u8],
    entry: &[u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<Vec<u8>> {
    let records = native_phar_records(data, public_key, openssl_expected, require_hash)?;
    let record = records.iter().find(|record| record.key() == entry)?;
    if record.directory {
        return None;
    }
    let payload = if record.complete {
        decode_phar_payload(record.stored, record.flags, record.uncompressed)?
    } else if record.flags & (PHAR_FLAG_GZIP | PHAR_FLAG_BZIP2) == 0 {
        record.stored.to_vec()
    } else {
        return None;
    };
    // php's first read of an entry of an unsigned phar checks its CRC-32 (`phar_postprocess_file()`).
    (record.crc_checked || crc32(&payload) == record.crc32).then_some(payload)
}

/// Extracts the PHAR compression mode from per-entry flags.
pub(super) fn phar_compression_from_flags(flags: u32) -> PharCompression {
    if flags & PHAR_FLAG_GZIP != 0 {
        PharCompression::Gzip
    } else if flags & PHAR_FLAG_BZIP2 != 0 {
        PharCompression::Bzip2
    } else {
        PharCompression::None
    }
}

/// Decodes a native PHAR entry payload according to its per-entry flags.
/// Rejects implausible declared expansion and stops after one byte beyond the
/// claimed output size so a forged header cannot drive unbounded decompression.
pub(super) fn decode_phar_payload(stored: &[u8], flags: u32, uncompressed: usize) -> Option<Vec<u8>> {
    if uncompressed > MAX_PHAR_ENTRY_DECOMPRESSED_BYTES {
        return None;
    }
    if flags & PHAR_FLAG_GZIP != 0 {
        if uncompressed > stored.len().checked_mul(MAX_PHAR_DECOMPRESSION_RATIO)? {
            return None;
        }
        let mut out = Vec::new();
        let decoder = flate2::read::DeflateDecoder::new(stored);
        decoder
            .take(u64::try_from(uncompressed.checked_add(1)?).ok()?)
            .read_to_end(&mut out)
            .ok()?;
        (out.len() == uncompressed).then_some(out)
    } else if flags & PHAR_FLAG_BZIP2 != 0 {
        if uncompressed > stored.len().checked_mul(MAX_PHAR_DECOMPRESSION_RATIO)? {
            return None;
        }
        let mut out = Vec::new();
        let decoder = bzip2_rs::DecoderReader::new(stored);
        decoder
            .take(u64::try_from(uncompressed.checked_add(1)?).ok()?)
            .read_to_end(&mut out)
            .ok()?;
        (out.len() == uncompressed).then_some(out)
    } else {
        (stored.len() == uncompressed).then(|| stored.to_vec())
    }
}

/// Inserts `payload` under `entry_name`, preserving compression for replacements.
pub(super) fn upsert_entry(entries: &mut Vec<ArchiveEntry>, entry_name: &[u8], payload: &[u8]) {
    if let Some(existing) = entries.iter_mut().find(|entry| entry.name == entry_name) {
        existing.payload.clear();
        existing.payload.extend_from_slice(payload);
    } else {
        entries.push(ArchiveEntry {
            name: entry_name.to_vec(),
            payload: payload.to_vec(),
            compression: PharCompression::None,
            metadata: Vec::new(),
            directory: false,
        });
    }
}

/// Returns the serialized per-file metadata for `entry_name`, or `None` if the
/// archive cannot be read or has no such entry. An entry whose payload does not read keeps
/// its metadata ([`parse_archive_listing_path`]). The entry is the first php keys under
/// `entry_name` ([`ArchiveEntry::key`]), so a zip or native directory answers by its name
/// without the stored `/`.
pub(super) fn get_file_metadata_bytes(archive_path: &[u8], entry_name: &[u8]) -> Option<Vec<u8>> {
    let path = std::path::Path::new(std::str::from_utf8(archive_path).ok()?);
    let archive = parse_archive_listing_path(path)?.1;
    let entry = archive.entries.iter().find(|e| e.key(archive.format) == entry_name)?;
    Some(entry.metadata.clone())
}

/// Sets (or clears, when `metadata` is empty) the per-file metadata for
/// `entry_name` and rewrites the archive. Fails if the entry does not exist. The entry is
/// found by its key as [`get_file_metadata_bytes`] finds it; a directory keeps its stored name
/// and kind through the rewrite.
pub(super) fn set_file_metadata_bytes(
    archive_path: &[u8],
    entry_name: &[u8],
    metadata: &[u8],
) -> Option<()> {
    let path = std::path::Path::new(std::str::from_utf8(archive_path).ok()?);
    if !implicit_rebuild_allowed(path) {
        return None;
    }
    let mut archive = parse_archive_path(path)?;
    let format = archive.format;
    let entry = archive.entries.iter_mut().find(|e| e.key(format) == entry_name)?;
    entry.metadata.clear();
    entry.metadata.extend_from_slice(metadata);
    let rebuilt = build_archive_value(&archive)?;
    std::fs::write(path, rebuilt).ok()
}

/// Reads per-file metadata addressed by a `phar://archive/entry` URL, splitting it
/// into archive path and entry name before delegating to [`get_file_metadata_bytes`].
pub(super) fn get_file_metadata_url(url: &[u8]) -> Option<Vec<u8>> {
    let rest = strip_phar_scheme(url)?;
    let rest = &*resolve_alias(rest);
    let (archive_path, internal) = split_archive_entry(rest)?;
    get_file_metadata_bytes(archive_path, php_open_entry_name(&internal)?)
}

/// Writes per-file metadata addressed by a `phar://archive/entry` URL, splitting it
/// into archive path and entry name before delegating to [`set_file_metadata_bytes`].
pub(super) fn set_file_metadata_url(url: &[u8], metadata: &[u8]) -> Option<()> {
    let rest = strip_phar_scheme(url)?;
    let rest = &*resolve_alias(rest);
    let (archive_path, internal) = split_archive_entry(rest)?;
    set_file_metadata_bytes(archive_path, php_open_entry_name(&internal)?, metadata)
}

/// Removes an archive entry and reports failure when no matching entry exists.
pub(super) fn remove_entry(entries: &mut Vec<ArchiveEntry>, entry_name: &[u8]) -> Option<()> {
    let index = entries.iter().position(|entry| entry.name == entry_name)?;
    entries.remove(index);
    Some(())
}

/// Removes the entry of `archive` php keys under `key` ([`ArchiveEntry::key`], so a directory
/// by its name without the trailing `/`) and reports failure when there is none.
pub(super) fn remove_entry_by_key(archive: &mut Archive, key: &[u8]) -> Option<()> {
    let format = archive.format;
    let index = archive.entries.iter().position(|entry| entry.key(format) == key)?;
    archive.entries.remove(index);
    Some(())
}

/// Builds a native PHAR archive from decoded entries, signed with
/// `signature_flag` when present.
pub(super) fn build_native_phar_archive(
    entries: &[ArchiveEntry],
    metadata: &[u8],
    stub: &[u8],
    alias: &[u8],
    signature_flag: Option<u32>,
) -> Option<Vec<u8>> {
    let mut manifest = Vec::new();
    let mut stored_entries = Vec::with_capacity(entries.len());
    manifest.extend_from_slice(&u32::try_from(entries.len()).ok()?.to_le_bytes());
    // php's `phar_flush()` writes API 1.1.1 (`PHAR_API_VERSION`) for an archive holding a
    // directory and 1.1.0 (`PHAR_API_VERSION_NODIR`) otherwise; its loader takes a name ending
    // in `/` for a directory only from 1.1.1, so a directory stays one and a 1.1.0 file named
    // `dir/` stays a file.
    if entries.iter().any(|entry| entry.directory) {
        manifest.extend_from_slice(&[0x11, 0x10]);
    } else {
        manifest.extend_from_slice(&[0x11, 0x00]);
    }
    let global_flags = if signature_flag.is_some() {
        PHAR_HDR_SIGNATURE
    } else {
        0
    };
    manifest.extend_from_slice(&global_flags.to_le_bytes());
    // Alias field: length-prefixed bytes (empty when the archive has none).
    manifest.extend_from_slice(&u32::try_from(alias.len()).ok()?.to_le_bytes());
    manifest.extend_from_slice(alias);
    // Global metadata field: length-prefixed serialized blob (empty when unset).
    manifest.extend_from_slice(&u32::try_from(metadata.len()).ok()?.to_le_bytes());
    manifest.extend_from_slice(metadata);
    for entry in entries {
        let name_len = u32::try_from(entry.name.len()).ok()?;
        let payload_len = u32::try_from(entry.payload.len()).ok()?;
        let stored = encode_phar_payload(&entry.payload, entry.compression)?;
        let stored_len = u32::try_from(stored.len()).ok()?;
        manifest.extend_from_slice(&name_len.to_le_bytes());
        manifest.extend_from_slice(&entry.name);
        manifest.extend_from_slice(&payload_len.to_le_bytes());
        manifest.extend_from_slice(&0u32.to_le_bytes());
        manifest.extend_from_slice(&stored_len.to_le_bytes());
        manifest.extend_from_slice(&crc32(&entry.payload).to_le_bytes());
        manifest.extend_from_slice(
            &(PHAR_FILE_MODE_0644 | phar_compression_flag(entry.compression)).to_le_bytes(),
        );
        // Per-entry metadata field: length-prefixed serialized blob (empty when unset).
        manifest.extend_from_slice(&u32::try_from(entry.metadata.len()).ok()?.to_le_bytes());
        manifest.extend_from_slice(&entry.metadata);
        stored_entries.push(stored);
    }

    let mut out = Vec::new();
    if stub.is_empty() {
        out.extend_from_slice(PHAR_DEFAULT_STUB);
    } else {
        out.extend_from_slice(stub);
    }
    out.extend_from_slice(&u32::try_from(manifest.len()).ok()?.to_le_bytes());
    out.extend_from_slice(&manifest);
    for stored in stored_entries {
        out.extend_from_slice(&stored);
    }
    if let Some(flag) = signature_flag {
        let digest = compute_signature(flag, None, &out)?;
        out.extend_from_slice(&digest);
        out.extend_from_slice(&flag.to_le_bytes());
        out.extend_from_slice(b"GBMB");
    }
    Some(out)
}

/// Encodes a native PHAR payload according to its preserved compression mode.
pub(super) fn encode_phar_payload(payload: &[u8], compression: PharCompression) -> Option<Vec<u8>> {
    match compression {
        PharCompression::None => Some(payload.to_vec()),
        PharCompression::Gzip => {
            let mut encoder =
                flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::default());
            encoder.write_all(payload).ok()?;
            encoder.finish().ok()
        }
        PharCompression::Bzip2 => {
            let mut encoder =
                bzip2::write::BzEncoder::new(Vec::new(), bzip2::Compression::default());
            encoder.write_all(payload).ok()?;
            encoder.finish().ok()
        }
    }
}

/// Returns the PHAR manifest flag for a compression mode.
pub(super) fn phar_compression_flag(compression: PharCompression) -> u32 {
    match compression {
        PharCompression::None => 0,
        PharCompression::Gzip => PHAR_FLAG_GZIP,
        PharCompression::Bzip2 => PHAR_FLAG_BZIP2,
    }
}

/// Converts PHP's PHAR compression constants into bridge compression modes.
pub(super) fn compression_from_php_constant(value: usize) -> Option<PharCompression> {
    match value {
        0 => Some(PharCompression::None),
        4_096 => Some(PharCompression::Gzip),
        8_192 => Some(PharCompression::Bzip2),
        _ => None,
    }
}
