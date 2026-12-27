//! Purpose:
//! Loads a tar PHAR's manifest the way php 8.5.10's `phar_parse_tarfile()` does, and decides
//! whether bytes are a tar archive to php's loader (`phar_is_tar()`).
//!
//! Called from:
//! - `crate::tar_read` (entry reads and the whole-archive parse), `crate::archive_api`
//!   (`url_stat` and format detection), `crate::signature` and `crate::compression`.
//!
//! Key details:
//! - Every header's checksum is checked; a first header without the `ustar` magic makes an
//!   old (v7) tar, whose checksum covers 257 bytes, until a header's 512-byte sum matches.
//! - Names lose one trailing `/`, GNU `L` records name the next header, pax `g`/`x` records
//!   are skipped, and the last record of a name replaces the earlier one in the manifest.
//! - Only a regular-file record (`0` or NUL type) skips its payload; any other record's
//!   payload is read as the next header, as php does.

use super::*;

/// One manifest entry of a tar PHAR: its name as php keys it, whether php takes it for a
/// directory, the target of a hard or symbolic link, the bytes its header declares (borrowed
/// from the archive and cut at its end), the header's timestamp and mode (what `stat()`
/// reports), and the metadata a `.phar/.metadata/` record gave it.
pub(super) struct TarManifestEntry<'a> {
    pub(super) name: Vec<u8>,
    pub(super) directory: bool,
    pub(super) link: Option<Vec<u8>>,
    pub(super) payload: &'a [u8],
    /// The header's `mtime` field, as php reports it through `stat()`.
    pub(super) timestamp: u32,
    /// The header's `mode` field; `stat()` reports its permission bits.
    pub(super) mode: u32,
    pub(super) metadata: Vec<u8>,
}

/// A tar PHAR's `.phar/signature.bin` record: where its header starts, which ends the signed
/// bytes, and its payload (`LE32(flag) ++ LE32(length) ++ signature`).
pub(super) struct TarSignature<'a> {
    pub(super) header_offset: usize,
    pub(super) payload: &'a [u8],
}

/// A tar PHAR's manifest as php's loader leaves it: the entries in the order their names first
/// appeared, the alias its `.phar/alias.txt` record carried (empty when none), the global
/// `.phar/.metadata.bin` payload and the signature record, if any.
pub(super) struct TarManifest<'a> {
    pub(super) entries: Vec<TarManifestEntry<'a>>,
    pub(super) alias: Vec<u8>,
    pub(super) metadata: Vec<u8>,
    pub(super) signature: Option<TarSignature<'a>>,
    index: std::collections::HashMap<Vec<u8>, usize>,
}

impl<'a> TarManifest<'a> {
    /// Returns the manifest entry php keys under `name`.
    pub(super) fn get(&self, name: &[u8]) -> Option<&TarManifestEntry<'a>> {
        self.index.get(name).map(|&at| &self.entries[at])
    }

    /// Follows `entry`'s hard or symbolic links to the entry whose bytes a read returns, as
    /// php's `phar_get_link_source()` does, or `None` for a link that leads nowhere or loops.
    ///
    /// Each link names its target literally, or with a leading `/` that is dropped. php also
    /// tries a relative link against the link's directory, but that lookup shortens the
    /// link's own name, so the second resolution of a `phar://` read fails it: such a link
    /// never reads through a php 8.5.10 stream, and it does not here. php's
    /// `PharFileInfo::getContent()` resolves once and does read it (#2991).
    pub(super) fn link_source<'m>(&'m self, entry: &'m TarManifestEntry<'a>) -> Option<&'m TarManifestEntry<'a>> {
        let mut current = entry;
        for _ in 0..=self.entries.len() {
            let Some(link) = &current.link else {
                return Some(current);
            };
            current = self
                .get(link)
                .or_else(|| link.strip_prefix(b"/").and_then(|rest| self.get(rest)))?;
        }
        None
    }

    /// Reports whether the archive holds `.phar/stub.php`, which makes it an executable phar
    /// to php, whatever the record's type.
    pub(super) fn has_stub(&self) -> bool {
        self.index.contains_key(PHAR_STUB_ENTRY)
    }

    /// Records `entry` under its name: a name seen before keeps its place and takes the new
    /// record, as `zend_hash_update_mem()` does in php's loader.
    fn insert(&mut self, entry: TarManifestEntry<'a>) {
        if let Some(&at) = self.index.get(&entry.name) {
            self.entries[at] = entry;
            return;
        }
        self.index.insert(entry.name.clone(), self.entries.len());
        self.entries.push(entry);
    }
}

/// The leading name php's `phar_is_tar()` refuses to take for a tar archive.
const PHP_OPEN_TAG: &[u8] = b"<?php";
/// Byte offset and width of a tar header's checksum field.
const TAR_CHECKSUM: std::ops::Range<usize> = 148..156;
/// Bytes of an old (v7) tar header, which its checksum covers.
const OLD_TAR_HEADER_LEN: usize = 257;
/// Name of the reserved alias record php validates while it loads a tar phar.
const PHAR_ALIAS_ENTRY: &[u8] = b".phar/alias.txt";
/// Prefix of every name php hands to its tar metadata reader.
const PHAR_METADATA_PREFIX: &[u8] = b".phar/.metadata";

/// Reads a tar number field as php's `phar_tar_number()` does: leading spaces are skipped,
/// octal digits accumulate in 32 bits (wrapping like php's `uint32_t`), and the first other
/// byte ends the number.
pub(super) fn php_tar_number(field: &[u8]) -> u32 {
    field
        .iter()
        .skip_while(|&&byte| byte == b' ')
        .take_while(|&&byte| (b'0'..=b'7').contains(&byte))
        .fold(0u32, |num, &byte| num.wrapping_mul(8).wrapping_add(u32::from(byte - b'0')))
}

/// Sums the first `len` header bytes as php's `phar_tar_checksum()` does once the loader has
/// blanked the checksum field to spaces.
fn tar_checksum_with_blank_field(header: &[u8], len: usize) -> u32 {
    header[..len]
        .iter()
        .enumerate()
        .map(|(at, &byte)| if TAR_CHECKSUM.contains(&at) { u32::from(b' ') } else { u32::from(byte) })
        .fold(0u32, u32::wrapping_add)
}

/// Rounds a tar size up to whole 512-byte blocks in 32 bits, as php's `(size+511)&~511`.
fn round_tar_blocks(size: u32) -> u32 {
    size.wrapping_add(511) & !511
}

/// The length of a NUL-terminated header field, at most the field's width.
fn field_len(field: &[u8]) -> usize {
    field.iter().position(|&byte| byte == 0).unwrap_or(field.len())
}

/// Reports whether php's `phar_open_from_fp()` takes `data` for a tar archive: it holds at
/// least one 512-byte header that does not start with `<?php`, and that header's checksum
/// matches, or the base name of `archive_name` holds `.tar` followed by its end or a `.`
/// (php's "probably a corrupted tar" guess). An empty `archive_name` makes no guess.
pub(super) fn php_is_tar(data: &[u8], archive_name: &[u8]) -> bool {
    let Some(header) = data.get(..512) else {
        return false;
    };
    if header.starts_with(PHP_OPEN_TAG) {
        return false;
    }
    if php_tar_number(&header[TAR_CHECKSUM]) == tar_checksum_with_blank_field(header, 512) {
        return true;
    }
    let base = match archive_name.iter().rposition(|&byte| byte == b'/') {
        Some(slash) => &archive_name[slash..],
        None => archive_name,
    };
    base.windows(4)
        .position(|window| window == b".tar")
        .is_some_and(|at| matches!(base.get(at + 4), None | Some(b'.')))
}

/// Walks a tar PHAR's headers as php 8.5.10's `phar_parse_tarfile()` does and returns the
/// manifest it builds, without authenticating the signature; `None` when php refuses the
/// archive: a short first header, a checksum mismatch, a truncated payload or header, a bad
/// GNU long name, a hard link to a name not yet loaded, a second non-empty metadata record
/// for the archive or for one entry, an unreadable metadata record, an alias over 511 bytes
/// or holding `/ \ : ;` or a line break, or a signature record that is too long, too short or
/// followed by anything but a zero block.
pub(super) fn walk_tar_manifest(data: &[u8]) -> Option<TarManifest<'_>> {
    let total = data.len();
    let mut manifest = TarManifest {
        entries: Vec::new(),
        alias: Vec::new(),
        metadata: Vec::new(),
        signature: None,
        index: std::collections::HashMap::new(),
    };
    let mut old = data.get(..512)?.get(257..262) != Some(b"ustar".as_slice());
    let mut long_name: Option<Vec<u8>> = None;
    let mut alias_seen = false;
    let mut header_at = 0usize;
    loop {
        let header = &data[header_at..header_at + 512];
        let payload_start = header_at + 512;
        let sum1 = php_tar_number(&header[TAR_CHECKSUM]);
        if sum1 == 0 && header.iter().all(|&byte| byte == 0) {
            break;
        }
        let mut sum2 = tar_checksum_with_blank_field(header, if old { OLD_TAR_HEADER_LEN } else { 512 });
        if old && sum2 != sum1 {
            let sum3 = tar_checksum_with_blank_field(header, 512);
            if sum3 == sum1 {
                // A ustar header without its magic: php reads the rest of the archive as ustar.
                sum2 = sum3;
                old = false;
            }
        }
        let size = php_tar_number(&header[124..136]);
        let typeflag = header[156];
        // The type byte php tests before skipping the payload: a read into its header buffer
        // (the alias below) overwrites it.
        let mut skip_typeflag = typeflag;
        if !old && matches!(typeflag, b'g' | b'x') {
            // pax global and per-file headers are skipped with their payload, unchecked.
            header_at = next_tar_header(total, payload_start, round_tar_blocks(size))?;
            if header_at == total {
                break;
            }
            continue;
        }
        let name_field = &header[0..100];
        if (old || header[345] == 0) && name_field[..field_len(name_field)] == *PHAR_SIGNATURE_ENTRY {
            let size = size as usize;
            if size > 511 || size <= 8 {
                return None;
            }
            let payload = data.get(payload_start..payload_start + size)?;
            manifest.signature = Some(TarSignature { header_offset: header_at, payload });
            // php reads the signature into its header buffer, so the type byte it then tests
            // is the payload's when the payload reaches it.
            let signature_typeflag = payload.get(156).copied().unwrap_or(typeflag);
            let mut after = payload_start + 512;
            if matches!(signature_typeflag, 0 | b'0') {
                after += 512;
            }
            let next = data.get(after..after.checked_add(512)?)?;
            if php_tar_number(&next[TAR_CHECKSUM]) == 0 && next.iter().all(|&byte| byte == 0) {
                break;
            }
            return None;
        }
        if long_name.is_none() && typeflag == b'L' {
            if size == 0 || size == u32::MAX {
                return None;
            }
            let size = size as usize;
            long_name = Some(data.get(payload_start..payload_start + size)?.to_vec());
            let after = payload_start + size.checked_add(511)? / 512 * 512;
            if after > total || after + 512 > total {
                return None;
            }
            header_at = after;
            continue;
        }
        let name = match long_name.take() {
            Some(name) => name,
            None if !old && header[345] != 0 => {
                let prefix = &header[345..500];
                let mut name = prefix[..field_len(prefix)].to_vec();
                name.push(b'/');
                name.extend_from_slice(&name_field[..field_len(name_field)]);
                name.pop_if(|last| *last == b'/');
                name
            }
            None => {
                let mut name = name_field[..field_len(name_field)].to_vec();
                name.pop_if(|last| *last == b'/');
                name
            }
        };
        if sum1 != sum2 {
            return None;
        }
        let mode = php_tar_number(&header[100..108]);
        let timestamp = php_tar_number(&header[136..148]);
        let mut tar_type = if old && typeflag == 0 { b'0' } else { typeflag };
        if old && tar_type == b'0' && mode & 0o170000 == 0o040000 {
            tar_type = b'5';
        }
        let link_field = &header[157..257];
        let link_target = &link_field[..field_len(link_field)];
        let link = match tar_type {
            b'1' if manifest.get(link_target).is_none() => return None,
            b'1' | b'2' => Some(link_target.to_vec()),
            _ => None,
        };
        let payload_end = payload_start.saturating_add(size as usize).min(total);
        manifest.insert(TarManifestEntry {
            name: name.clone(),
            directory: tar_type == b'5',
            link,
            payload: &data[payload_start..payload_end],
            timestamp,
            mode,
            metadata: Vec::new(),
        });
        if name.starts_with(PHAR_METADATA_PREFIX) {
            let bytes = data.get(payload_start..payload_start + size as usize)?;
            if name == PHAR_METADATA_ENTRY {
                if !manifest.metadata.is_empty() {
                    return None;
                }
                manifest.metadata = bytes.to_vec();
            } else if name.len() >= PHAR_FILE_METADATA_PREFIX.len() + PHAR_FILE_METADATA_SUFFIX.len() + 1 {
                // php strips the suffix's length without comparing it.
                let target = name[PHAR_FILE_METADATA_PREFIX.len()..name.len() - PHAR_FILE_METADATA_SUFFIX.len()].to_vec();
                if let Some(&target_at) = manifest.index.get(&target) {
                    if !manifest.entries[target_at].metadata.is_empty() {
                        return None;
                    }
                    manifest.entries[target_at].metadata = bytes.to_vec();
                }
            }
        } else if !alias_seen && name == PHAR_ALIAS_ENTRY {
            if size > 511 {
                return None;
            }
            let alias = data.get(payload_start..payload_start + size as usize)?;
            if alias.iter().any(|byte| b"/\\:;\n\r".contains(byte)) {
                return None;
            }
            manifest.alias = alias.to_vec();
            alias_seen = true;
            // php reads the alias into its header buffer and ends it with a NUL there.
            skip_typeflag = match alias.len() {
                156 => 0,
                len if len > 156 => alias[156],
                _ => typeflag,
            };
        }
        let mut after = payload_start;
        let rounded = round_tar_blocks(size);
        if matches!(skip_typeflag, 0 | b'0') && rounded > 0 {
            after = after.checked_add(rounded as usize)?;
            if after > total {
                return None;
            }
        }
        if after == total {
            break;
        }
        if after + 512 > total {
            return None;
        }
        header_at = after;
    }
    Some(manifest)
}

/// Skips a pax payload of `rounded` bytes from `payload_start` and returns where php reads the
/// next header, `total` when the archive ends there, or `None` when the skip or the next header
/// runs past the end.
fn next_tar_header(total: usize, payload_start: usize, rounded: u32) -> Option<usize> {
    let after = payload_start.checked_add(rounded as usize)?;
    if after > total || (after != total && after + 512 > total) {
        return None;
    }
    Some(after)
}

/// Loads a tar PHAR as php does before an entry opens or its `url_stat` answers: the manifest
/// walk of [`walk_tar_manifest`], then the signature, which covers every byte before its
/// record's header. A hash signature compares its first digest-length bytes (php ignores the
/// length word); an OpenSSL signature needs `public_key`. `openssl_expected` (an adjacent
/// `<archive>.pubkey`) refuses any other signature and a missing one; `require_hash` (php's
/// `phar.require_hash`) refuses an unsigned archive holding `.phar/stub.php`.
pub(super) fn load_tar_manifest<'a>(
    data: &'a [u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<TarManifest<'a>> {
    let manifest = walk_tar_manifest(data)?;
    match &manifest.signature {
        Some(signature) => {
            let flag = le32(signature.payload, 0)?;
            let expected = &signature.payload[8..];
            let signed = &data[..signature.header_offset];
            if is_openssl_signature_flag(flag) {
                rsa_openssl_verify(signed, expected, public_key?, flag)?;
            } else {
                if openssl_expected {
                    return None;
                }
                let digest = expected.get(..signature_digest_len(flag)?)?;
                if compute_signature(flag, None, signed)? != digest {
                    return None;
                }
            }
        }
        None if openssl_expected || (require_hash && manifest.has_stub()) => return None,
        None => {}
    }
    Some(manifest)
}
