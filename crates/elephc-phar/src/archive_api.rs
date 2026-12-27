//! Purpose:
//! Rust-facing PHAR extraction, listing, mutation, metadata, and stub operations.
//!
//! Called from:
//! - The crate facade, C ABI wrappers, and PHAR unit tests.
//!
//! Key details:
//! - Existing archive formats and per-entry compression are preserved on mutation.

use super::*;

/// Returns what follows the `phar://` scheme of `url`, which php's `phar_parse_url()` matches
/// without regard to ASCII case (`PHAR://`, `Phar://`), or `None` for another scheme.
pub(crate) fn strip_phar_scheme(url: &[u8]) -> Option<&[u8]> {
    let scheme = url.get(..7)?;
    scheme.eq_ignore_ascii_case(b"phar://").then(|| &url[7..])
}

/// Extracts a `phar://archive/entry` URL into bytes.
///
/// The archive portion is found by scanning slash-delimited prefixes until one
/// names an existing file. This matches PHP's archive-boundary behavior while
/// also supporting `.phar`, `.tar`, and `.zip` suffixes without hardcoding an
/// extension list.
pub fn extract_url_bytes(url: &[u8]) -> Option<Vec<u8>> {
    let rest = strip_phar_scheme(url)?;
    let rest = &*resolve_alias(rest);
    let (archive_path, internal) = split_archive_entry(rest)?;
    // php's open checks the name first (`phar_get_entry_info_dir()`); the root names no file.
    let entry = php_open_entry_name(&internal)?;
    let archive_path = std::str::from_utf8(archive_path).ok()?;
    let path = std::path::Path::new(archive_path);
    let data = std::fs::read(path).ok()?;
    let openssl_expected = archive_public_key_path(path).exists();
    let public_key = read_archive_public_key(path);
    extract_archive_entry(
        &data,
        archive_path.as_bytes(),
        entry,
        public_key.as_ref(),
        openssl_expected,
        require_hash(),
    )
}

/// What [`url_stat_kind`] finds: nothing, an entry of the manifest, or a directory.
pub const URL_STAT_MISSING: usize = 0;
pub const URL_STAT_FILE: usize = 1;
pub const URL_STAT_DIRECTORY: usize = 2;

/// Reports what php's phar `url_stat` (`phar_wrapper_stat()`) finds at a `phar://` URL, which
/// `php_resolve_path()` asks before it settles on a candidate: [`URL_STAT_FILE`] for an entry,
/// [`URL_STAT_DIRECTORY`] for a directory record (a tar type `5` record, a ZIP or native name
/// ending in `/`) or a path some entry lies under (php's virtual directories), and
/// [`URL_STAT_MISSING`] when the archive does not load or holds neither. The URL is split, read and authenticated
/// as [`extract_url_bytes`] does, and the archive is loaded as its extraction loads it, from
/// the manifest alone: an entry whose payload does not decode is still found, as in php. The
/// folded entry name is looked up as it is, without the open's checks, so the archive root
/// (an empty name) is a directory and `//a.ini` (the name `/a.ini`) finds nothing.
pub fn url_stat_kind(url: &[u8]) -> usize {
    let Some((archive_path, entry)) = strip_phar_scheme(url).and_then(split_archive_entry) else {
        return URL_STAT_MISSING;
    };
    let Some(names) = load_manifest_names(archive_path) else {
        return URL_STAT_MISSING;
    };
    let entry = entry.as_slice();
    if entry.is_empty() {
        return URL_STAT_DIRECTORY;
    }
    if let Some((_, directory)) = names.iter().find(|(name, _)| name == entry) {
        return if *directory { URL_STAT_DIRECTORY } else { URL_STAT_FILE };
    }
    if is_virtual_dir(&names, entry) {
        URL_STAT_DIRECTORY
    } else {
        URL_STAT_MISSING
    }
}

/// Answers php's `Phar::offsetExists()` for `name` in the archive at `archive_path`: a name
/// the manifest keys an entry under (a directory record included) exists unless it is one of
/// the magic `.phar` names ([`php_is_magic_phar`]), which php hides from the array interface,
/// and any other name exists when it is one of php's virtual directories (a path some entry
/// lies under, `.phar` ones included).
/// The name is looked up as written, never folded, so `a.ini/`, `./a.ini` and `/a.ini` miss.
/// The archive loads as [`url_stat_kind`] loads it; one that does not load holds nothing.
pub fn has_entry(archive_path: &[u8], name: &[u8]) -> bool {
    let Some(names) = load_manifest_names(archive_path) else {
        return false;
    };
    if names.iter().any(|(entry, _)| entry == name) {
        return !php_is_magic_phar(name);
    }
    is_virtual_dir(&names, name)
}

/// Reports whether `name` is a magic `.phar` name, as php's `phar_path_is_magic_phar_ex()`
/// decides: after one leading `/`, `.phar` itself or a name under `.phar/` or `.phar\`, so
/// `.pharx` is an ordinary entry.
pub(super) fn php_is_magic_phar(name: &[u8]) -> bool {
    let name = name.strip_prefix(b"/").unwrap_or(name);
    match name.strip_prefix(b".phar") {
        Some(rest) => rest.is_empty() || rest[0] == b'/' || rest[0] == b'\\',
        None => false,
    }
}

/// Loads the manifest names of the archive at `archive_path` as the `phar://` reader loads the
/// archive (the same container detection, walk and authentication under the current
/// `phar.require_hash` policy), or `None` when the path is not UTF-8 or the archive does not
/// read or load.
pub(super) fn load_manifest_names(archive_path: &[u8]) -> Option<Vec<(Vec<u8>, bool)>> {
    let archive_path = std::str::from_utf8(archive_path).ok()?;
    let path = std::path::Path::new(archive_path);
    let data = std::fs::read(path).ok()?;
    let openssl_expected = archive_public_key_path(path).exists();
    let public_key = read_archive_public_key(path);
    archive_manifest_names(
        &data,
        archive_path.as_bytes(),
        public_key.as_ref(),
        openssl_expected,
        require_hash(),
    )
}

/// Reports whether `dir` is one of php's virtual directories for these manifest names, which
/// `phar_add_virtual_dirs()` builds from every name's prefixes that end before a `/`: a
/// non-empty `dir` that some name continues with `/`.
pub(super) fn is_virtual_dir(names: &[(Vec<u8>, bool)], dir: &[u8]) -> bool {
    !dir.is_empty()
        && names.iter().any(|(name, _)| {
            name.len() > dir.len() && name.starts_with(dir) && name[dir.len()] == b'/'
        })
}

/// The container php's `phar_open_from_fp()` takes an archive for.
pub(super) enum PharContainer {
    Zip,
    Tar,
    Native,
}

/// Removes an archive's whole-file gzip and bzip2 layers and picks its container as php's
/// `phar_open_from_fp()` does: fewer than 18 bytes (a `__HALT_COMPILER();` token) or a third
/// compressed layer fail, a `PK\x03\x04` start is ZIP, a first header [`php_is_tar`] accepts
/// (by checksum, or by the `.tar` in `archive_name`'s base name) is tar, and anything else is
/// searched as a native PHAR.
pub(super) fn php_loader_container<'d>(
    archive: &'d [u8],
    archive_name: &[u8],
) -> Option<(std::borrow::Cow<'d, [u8]>, PharContainer)> {
    let mut bytes = std::borrow::Cow::Borrowed(archive);
    let mut layers = 0;
    loop {
        if bytes.len() < 18 {
            return None;
        }
        let gzip = bytes.starts_with(b"\x1f\x8b\x08");
        if !gzip && !bytes.starts_with(b"BZh") {
            break;
        }
        layers += 1;
        if layers > 2 {
            return None;
        }
        let inflated = if gzip {
            decompress_gzip_stream(&bytes)?
        } else {
            decompress_bzip2_stream(&bytes)?
        };
        bytes = std::borrow::Cow::Owned(inflated);
    }
    let container = if bytes.starts_with(b"PK\x03\x04") {
        PharContainer::Zip
    } else if php_is_tar(&bytes, archive_name) {
        PharContainer::Tar
    } else {
        PharContainer::Native
    };
    Some((bytes, container))
}

/// Loads an archive's manifest as its extraction does ([`php_loader_container`], then the ZIP,
/// tar or native PHAR walk, with the same authentication), without decoding an entry, and
/// lists the names php keys its entries under with whether each is a directory record. The
/// `.phar/` files stay in, as php's stream wrapper reaches them, but for the ZIP signature
/// record, which php's loader does not keep. A ZIP name loses the trailing `/` that makes it a
/// directory, as a native one does from API 1.1.1 ([`NativeRecord::key`]); a tar record is a
/// directory by its type.
pub(super) fn archive_manifest_names(
    archive: &[u8],
    archive_name: &[u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<Vec<(Vec<u8>, bool)>> {
    let (bytes, container) = php_loader_container(archive, archive_name)?;
    Some(match container {
        PharContainer::Zip => zip_records(&bytes, public_key, openssl_expected, require_hash)?
            .into_iter()
            .filter(|record| zip_loader_name(record.name) != PHAR_SIGNATURE_ENTRY)
            .map(|record| {
                let name = zip_loader_name(record.name);
                (name.to_vec(), name.len() != record.name.len())
            })
            .collect(),
        PharContainer::Tar => load_tar_manifest(&bytes, public_key, openssl_expected, require_hash)?
            .entries
            .into_iter()
            .map(|entry| (entry.name, entry.directory))
            .collect(),
        PharContainer::Native => native_phar_records(&bytes, public_key, openssl_expected, require_hash)?
            .into_iter()
            .map(|record| (record.key().to_vec(), record.directory))
            .collect(),
    })
}

/// Reports whether a path is readable under the current `phar.require_hash` policy.
///
/// A missing path is valid because `Phar`/`PharData` create new archives. An existing
/// archive that fails signature validation is not, so the OOP constructor can raise
/// php-src's `UnexpectedValueException` instead of silently presenting an empty
/// archive. Data archives (`PharData`) stay unsigned in PHP, so `is_data` relaxes the
/// require-hash policy while keeping a present signature authenticated.
pub fn archive_is_valid(archive_path: &[u8], is_data: bool) -> bool {
    let Some(path) = std::str::from_utf8(archive_path).ok() else {
        return false;
    };
    let path = std::path::Path::new(path);
    if !path.exists() {
        return true;
    }
    crate::compression::archive_signature_is_valid(path, is_data)
}

/// Returns the php-src rejection message for an archive the OOP constructor must refuse.
///
/// The boolean validity probe only tells the constructor that opening failed; this
/// diagnostic pass names the same cause php-src reports (missing signature, or a
/// keyless signature downgraded under a trusted `<archive>.pubkey`). Returns `None`
/// when the path is missing or the archive passes the active policy. A non-UTF-8
/// path is rejected, matching `archive_is_valid()`.
pub fn archive_validation_error(archive_path: &[u8], is_data: bool) -> Option<String> {
    // A path that is not valid UTF-8 cannot be opened by PHP's filesystem layer
    // either. `archive_is_valid()` already rejects it, so report a rejection here
    // instead of returning `None` (which the constructor reads as "valid").
    let path_text = match std::str::from_utf8(archive_path) {
        Ok(text) => text.to_string(),
        Err(_) => {
            return Some(format!(
                "phar \"{}\" is not a valid phar archive",
                String::from_utf8_lossy(archive_path)
            ));
        }
    };
    let path = std::path::Path::new(&path_text);
    if !path.exists() {
        return None;
    }
    if crate::compression::archive_signature_is_valid(path, is_data) {
        return None;
    }
    // Reaching this point means the archive was rejected. A read or decompression
    // failure is a rejection cause too, not "no error": otherwise a truncated gzip
    // PHAR would be accepted as an empty object.
    let generic = || format!("phar \"{path_text}\" is not a valid phar archive");
    let raw = match std::fs::read(path) {
        Ok(raw) => raw,
        Err(_) => return Some(generic()),
    };
    // An archive php's loader refuses whatever the signature policy is (a corrupted tar,
    // a truncated manifest, a broken digest) gets the generic text: php names the loader's
    // error there, which the bridge does not report (#2942). Only an archive that loads once
    // the policy is relaxed was refused for its signature, which the messages below name.
    let public_key = read_archive_public_key(path);
    if archive_manifest_names(&raw, archive_path, public_key.as_ref(), false, false).is_none() {
        return Some(generic());
    }
    let data = match uncompressed_archive_bytes(&raw) {
        Some(data) => data,
        None => return Some(generic()),
    };
    let openssl_expected = archive_public_key_path(path).exists();
    Some(crate::signature::signature_rejection_message(
        &path_text,
        &data,
        openssl_expected,
        is_data,
    ))
}

/// Extracts `entry` from already-loaded archive bytes.
///
/// Container-family dispatch follows ZIP/TAR magic before falling back to native
/// PHAR. OpenSSL-signed archives are rejected because this byte-only API has no
/// filesystem path from which to load `<archive>.pubkey`; use [`extract_url_bytes`]
/// when signature authentication is required.
pub fn extract_entry_bytes(archive: &[u8], entry: &[u8]) -> Option<Vec<u8>> {
    extract_archive_entry(archive, b"", entry, None, false, false)
}

/// Extracts one entry after authenticating and dispatching the archive family as php's loader
/// does ([`php_loader_container`]); `archive_name` is the archive's path, whose base name lets
/// php take a `.tar` file for a tar archive even when its first checksum fails.
///
/// Each container parser authenticates and scans archive structure globally but
/// copies or decompresses only the requested payload.
fn extract_archive_entry(
    archive: &[u8],
    archive_name: &[u8],
    entry: &[u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<Vec<u8>> {
    let (bytes, container) = php_loader_container(archive, archive_name)?;
    match container {
        PharContainer::Zip => {
            parse_zip_entry_with_public_key(&bytes, entry, public_key, openssl_expected, require_hash)
        }
        PharContainer::Tar => {
            parse_tar_entry_with_public_key(&bytes, entry, public_key, openssl_expected, require_hash)
        }
        PharContainer::Native => parse_native_phar_entry_with_public_key(
            &bytes,
            entry,
            public_key,
            openssl_expected,
            require_hash,
        ),
    }
}

/// Serializes every supported entry name from an archive on disk.
///
/// The output is a packed sequence of `u64 little-endian length` followed by
/// raw entry-name bytes. This keeps the C ABI simple while letting generated
/// code build a PHP string array without knowing the archive format. An entry whose payload
/// does not read is still listed ([`parse_archive_listing_path`]), as php lists it.
///
/// Each name is the key php gives the entry ([`ArchiveEntry::key`]): a directory record loses
/// its trailing `/`, matching how `has_entry`, `url_stat` and the entry ops look the same
/// record up. Listing the raw stored name instead keyed a directory as `dir/` while every
/// other lookup keyed it as `dir`, so iteration handed the PHP level a name no other API
/// would find.
pub fn entry_names_bytes(archive_path: &[u8]) -> Option<Vec<u8>> {
    let archive_path = std::str::from_utf8(archive_path).ok()?;
    let archive = parse_archive_listing_path(std::path::Path::new(archive_path))?.1;
    let mut out = Vec::new();
    for entry in &archive.entries {
        let key = entry.key(archive.format);
        let name_len = u64::try_from(key.len()).ok()?;
        out.extend_from_slice(&name_len.to_le_bytes());
        out.extend_from_slice(key);
    }
    Some(out)
}

/// Inserts or replaces one entry in an archive on disk.
///
/// Missing archives are created as native PHAR unless the path extension is
/// `.tar` or `.zip`. Existing native PHAR, tar, and ZIP archives are read,
/// decoded, updated, and rewritten in their original archive family.
pub fn put_entry_bytes(
    archive_path: &[u8],
    entry_name: &[u8],
    payload: &[u8],
) -> Option<usize> {
    if entry_name.is_empty() {
        return None;
    }
    let archive_path = std::str::from_utf8(archive_path).ok()?;
    let path = std::path::Path::new(archive_path);
    // A `.pubkey` sidecar expects an OpenSSL signature; this implicit rebuild
    // would replace it with SHA1 and leave the sidecar in place.
    if !implicit_rebuild_allowed(path) {
        return None;
    }
    let mut archive = if path.exists() {
        parse_archive_path(path)?
    } else {
        empty_archive_for_path(path)
    };
    if write_target_is_directory(archive_path.as_bytes(), entry_name) {
        return None;
    }
    upsert_entry(&mut archive.entries, entry_name, payload);
    let out = build_archive_value(&archive)?;
    std::fs::write(path, out).ok()?;
    Some(payload.len())
}

/// Inserts or replaces one uncompressed entry described by a full `phar://` URL.
///
/// The write splitter mirrors codegen's literal write handling: prefer the
/// first `.phar/` boundary when present, otherwise use the final slash as the
/// archive/entry separator.
pub fn put_url_bytes(url: &[u8], payload: &[u8]) -> Option<usize> {
    let rest = strip_phar_scheme(url)?;
    let rest = &*resolve_alias(rest);
    let (archive_path, entry_name) = split_write_url_entry(rest)?;
    put_entry_bytes(archive_path, &entry_name, payload)
}

/// Reports whether php 8.5.10 refuses a write of `entry_name` into the archive at
/// `archive_path` because its manifest keys a directory under that name: `phar_get_entry_info()`
/// finds the record and the new entry cannot be added over it, so `fopen()`,
/// `file_put_contents()` and `offsetSet()` fail and the directory stays. The record is the one
/// php's loader keeps: the first zip or native record of the key, the last tar one. A virtual
/// directory has no record, and php writes a file of that name. False when the archive is
/// missing or does not load.
pub(super) fn write_target_is_directory(archive_path: &[u8], entry_name: &[u8]) -> bool {
    load_manifest_names(archive_path)
        .and_then(|names| names.into_iter().find(|(key, _)| key == entry_name))
        .is_some_and(|(_, directory)| directory)
}

/// Removes one entry from an archive on disk.
///
/// Existing native PHAR, tar, and ZIP archives are decoded and rewritten in
/// their original archive family. Missing archives or missing entries return
/// `None`, matching PHP's false-result path for failed `unlink()`.
pub fn delete_entry_bytes(archive_path: &[u8], entry_name: &[u8]) -> Option<()> {
    if entry_name.is_empty() {
        return None;
    }
    let archive_path = std::str::from_utf8(archive_path).ok()?;
    let path = std::path::Path::new(archive_path);
    if !implicit_rebuild_allowed(path) {
        return None;
    }
    let mut archive = parse_archive_path(path)?;
    remove_entry(&mut archive.entries, entry_name)?;
    let out = build_archive_value(&archive)?;
    std::fs::write(path, out).ok()?;
    Some(())
}

/// Removes one entry described by a full `phar://` URL.
pub fn delete_url_bytes(url: &[u8]) -> Option<()> {
    let rest = strip_phar_scheme(url)?;
    let rest = &*resolve_alias(rest);
    let (archive_path, entry_name) = split_write_url_entry(rest)?;
    delete_entry_bytes(archive_path, &entry_name)
}

/// Updates all supported entry compression flags in an archive on disk.
///
/// Compression codes follow PHP's `Phar::NONE`, `Phar::GZ`, and `Phar::BZ2`
/// constants. Native PHAR supports gzip and bzip2 entry payloads, ZIP supports
/// stored and deflated entries, and tar returns `None` because compression is
/// archive-wide rather than per-entry.
pub fn set_archive_compression(archive_path: &[u8], compression_code: usize) -> Option<()> {
    let compression = compression_from_php_constant(compression_code)?;
    let archive_path = std::str::from_utf8(archive_path).ok()?;
    let path = std::path::Path::new(archive_path);
    if !implicit_rebuild_allowed(path) {
        return None;
    }
    let mut archive = parse_archive_path(path)?;
    if matches!(archive.format, ArchiveFormat::Tar) {
        return None;
    }
    if matches!(archive.format, ArchiveFormat::Zip)
        && matches!(compression, PharCompression::Bzip2)
    {
        return None;
    }
    for entry in &mut archive.entries {
        entry.compression = compression;
    }
    let out = build_archive_value(&archive)?;
    std::fs::write(path, out).ok()?;
    Some(())
}

/// Reads an archive's serialized global metadata blob (empty when unset), also when an entry's
/// payload does not read ([`parse_archive_listing_path`]).
pub(super) fn get_metadata_bytes(archive_path: &[u8]) -> Option<Vec<u8>> {
    let path = std::str::from_utf8(archive_path).ok()?;
    Some(parse_archive_listing_path(std::path::Path::new(path))?.1.metadata)
}

/// Reads an archive's alias: the one bound by `new Phar(..., $alias)` for this path, else the
/// one stored in the archive (its native manifest or `.phar/alias.txt` record; empty when none).
pub(super) fn get_alias_bytes(archive_path: &[u8]) -> Option<Vec<u8>> {
    if let Some(alias) = registered_alias_for_path(archive_path) {
        return Some(alias);
    }
    let path = std::str::from_utf8(archive_path).ok()?;
    Some(parse_archive_path(std::path::Path::new(path))?.alias)
}

/// Returns the archive `alias` is bound to, canonicalized as php reports it.
pub(super) fn alias_archive_bytes(alias: &[u8]) -> Option<Vec<u8>> {
    archive_path_for_alias(alias)
}

/// Reads an archive's stub bytes (empty when unset / default), also when an entry's payload
/// does not read ([`parse_archive_listing_path`]).
pub(super) fn get_stub_bytes(archive_path: &[u8]) -> Option<Vec<u8>> {
    let path = std::str::from_utf8(archive_path).ok()?;
    Some(parse_archive_listing_path(std::path::Path::new(path))?.1.stub)
}

/// Sets an archive's global metadata, preserving all entries and the stub.
///
/// Creates the archive (format chosen by extension) when it does not yet exist.
pub(super) fn set_metadata_bytes(archive_path: &[u8], metadata: &[u8]) -> Option<()> {
    let path_str = std::str::from_utf8(archive_path).ok()?;
    let path = std::path::Path::new(path_str);
    if !implicit_rebuild_allowed(path) {
        return None;
    }
    let mut archive = read_or_new_archive(path)?;
    archive.metadata = metadata.to_vec();
    std::fs::write(path, build_archive_value(&archive)?).ok()?;
    Some(())
}

/// Sets an archive's stub, preserving all entries and global metadata.
///
/// The stub must contain `__HALT_COMPILER();` (matching PHP); creates the archive
/// (format chosen by extension) when it does not yet exist.
pub(super) fn set_stub_bytes(archive_path: &[u8], stub: &[u8]) -> Option<()> {
    if find_subslice(stub, b"__HALT_COMPILER();").is_none() {
        return None;
    }
    let path_str = std::str::from_utf8(archive_path).ok()?;
    let path = std::path::Path::new(path_str);
    if !implicit_rebuild_allowed(path) {
        return None;
    }
    let mut archive = read_or_new_archive(path)?;
    archive.stub = stub.to_vec();
    // A stub makes this an executable phar. PHP signs new executable archives with its
    // default algorithm; a `PharData` container keeps `None` because it never persists a
    // stub on construction.
    if archive.signature_flag.is_none() {
        archive.signature_flag = Some(PHAR_SHA256_SIGNATURE_TYPE);
    }
    std::fs::write(path, build_archive_value(&archive)?).ok()?;
    Some(())
}

/// Parses an existing archive, or builds an empty one whose format follows the path.
pub(super) fn read_or_new_archive(path: &std::path::Path) -> Option<Archive> {
    if path.exists() {
        parse_archive_path(path)
    } else {
        Some(empty_archive_for_path(path))
    }
}

/// Builds the empty archive a missing path would create.
///
/// A native `.phar` is an executable archive by convention, so it starts with PHP's
/// default SHA-256 signature. Tar and ZIP containers start unsigned: a `PharData`
/// entry write is an explicit data archive, and PHP never signs those unless
/// `setSignatureAlgorithm()` is called. Executable `Phar` construction in a tar/ZIP
/// path persists its default stub through [`set_stub_bytes`], which adds the same
/// default signature. Unsigned legacy archives stay readable only while
/// `phar.require_hash` is relaxed.
pub(super) fn empty_archive_for_path(path: &std::path::Path) -> Archive {
    let format = format_for_new_archive_path(path);
    let signature_flag = matches!(format, ArchiveFormat::NativePhar)
        .then_some(PHAR_SHA256_SIGNATURE_TYPE);
    Archive {
        entries: Vec::new(),
        format,
        metadata: Vec::new(),
        stub: Vec::new(),
        alias: path
            .to_str()
            .and_then(|p| registered_alias_for_path(p.as_bytes()))
            .unwrap_or_default(),
        signature_flag,
        stats: Vec::new(),
        max_timestamp: 0,
    }
}

/// Counts the reserved `.phar/*` control entries php keeps in a tar or zip phar's manifest and
/// therefore reports through `count($phar)`, while hiding them from iteration.
///
/// php's tar and zip manifests hold, besides the visible files, `.phar/stub.php` (every
/// executable `Phar` that holds an entry; a `PharData` has none), `.phar/alias.txt` (an alias was
/// set) and, for tar only, `.phar/.metadata.bin` (global metadata) plus one
/// `.phar/.metadata/<entry>/.metadata.bin` per entry carrying metadata; zip keeps those two in
/// the archive comment and the entry comments instead. `.phar/signature.bin` is consumed while
/// the archive is opened and never counted. A native phar keeps all of it in its manifest header.
pub fn hidden_entry_count(archive_path: &[u8], is_data: bool) -> usize {
    let Ok(path) = std::str::from_utf8(archive_path) else {
        return 0;
    };
    let Some(archive) = parse_archive_path(std::path::Path::new(path)) else {
        return 0;
    };
    if matches!(archive.format, ArchiveFormat::NativePhar) {
        return 0;
    }
    let mut hidden = 0;
    // php materializes the stub entry together with the first real entry, so an archive that
    // only exists because its constructor wrote the default stub still counts as empty.
    if !archive.entries.is_empty() && (!is_data || !archive.stub.is_empty()) {
        hidden += 1;
    }
    if !archive.alias.is_empty() {
        hidden += 1;
    }
    if matches!(archive.format, ArchiveFormat::Tar) {
        if !archive.metadata.is_empty() {
            hidden += 1;
        }
        hidden += archive
            .entries
            .iter()
            .filter(|entry| !entry.metadata.is_empty())
            .count();
    }
    hidden
}
