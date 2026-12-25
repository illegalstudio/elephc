//! Purpose:
//! Tar-based PHAR reads on top of php's manifest walk: the whole-archive parse behind the
//! archive API and the read of one entry behind a `phar://` URL.
//!
//! Called from:
//! - Shared archive dispatch (`crate::compression`, `crate::archive_api`) and the signing
//!   operations in `crate::signature`.
//!
//! Key details:
//! - Both reads take the manifest `crate::tar_manifest` loads, so they agree with php's loader
//!   (and with `url_stat`) on which records exist and which record a name means.
//! - The archive API keeps php's reserved `.phar/` files out of its entry list; a `phar://`
//!   read reaches them, as php's stream wrapper does.

use super::*;

/// Parses a tar-based phar into regular entries plus its global metadata, stub and alias.
///
/// The archive loads as php loads it ([`load_tar_manifest`]), OpenSSL signatures included.
/// The reserved `.phar/stub.php` and `.phar/.metadata.bin` files become the stub and metadata,
/// the reserved `.phar/alias.txt` file becomes the alias, metadata records attach to the
/// entries they name, and any other `.phar/*` file, directory and link record stays out of the
/// entry list. Every visible file and explicit directory record also feeds the `stat()` table
/// php's stream wrapper answers from.
pub(super) fn parse_tar_archive_with_public_key(
    data: &[u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<Archive> {
    let manifest = load_tar_manifest(data, public_key, openssl_expected, require_hash)?;
    let mut entries = Vec::new();
    let mut stats = Vec::new();
    let mut stub = Vec::new();
    for entry in &manifest.entries {
        if entry.directory {
            // An explicit directory record: not an extractable entry, but `stat()` sees it.
            if !entry.name.is_empty() && !is_phar_control_entry(&entry.name) {
                stats.push(EntryStat {
                    name: entry.name.clone(),
                    size: 0,
                    timestamp: entry.timestamp,
                    perms: 0x1ff,
                    is_dir: true,
                });
            }
            continue;
        }
        if entry.link.is_some() {
            continue;
        }
        if entry.name == PHAR_STUB_ENTRY {
            stub = entry.payload.to_vec();
        } else if !is_phar_control_entry(&entry.name) {
            stats.push(EntryStat {
                name: entry.name.clone(),
                size: entry.payload.len() as u64,
                timestamp: entry.timestamp,
                perms: entry.mode & 0x1ff,
                is_dir: false,
            });
            entries.push(ArchiveEntry {
                name: entry.name.clone(),
                payload: entry.payload.to_vec(),
                compression: PharCompression::None,
                metadata: entry.metadata.clone(),
                directory: false,
            });
        }
    }
    Some(Archive {
        entries,
        format: ArchiveFormat::Tar,
        metadata: manifest.metadata.clone(),
        stub,
        alias: manifest.alias.clone(),
        signature_flag: manifest.signature.as_ref().and_then(|signature| le32(signature.payload, 0)),
        stats,
        max_timestamp: 0,
    })
}

/// Loads a tar PHAR as php does and copies the bytes `entry` reads: the manifest entry of that
/// name, followed through its hard or symbolic links ([`TarManifest::link_source`]). A
/// directory record, a missing name and a link that leads nowhere read nothing; a link to a
/// directory reads that record's (normally empty) bytes, as in php.
pub(super) fn parse_tar_entry_with_public_key(
    data: &[u8],
    entry: &[u8],
    public_key: Option<&rsa::RsaPublicKey>,
    openssl_expected: bool,
    require_hash: bool,
) -> Option<Vec<u8>> {
    let manifest = load_tar_manifest(data, public_key, openssl_expected, require_hash)?;
    let found = manifest.get(entry)?;
    if found.directory {
        return None;
    }
    Some(manifest.link_source(found)?.payload.to_vec())
}

/// Rounds a tar payload length up to the next 512-byte block count.
pub(super) fn round_up_to_512(len: usize) -> Option<usize> {
    len.checked_add(511).map(|n| (n / 512) * 512)
}
