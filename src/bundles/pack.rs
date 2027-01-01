//! Purpose:
//! Packs the bridge bundle of one target from a directory of built archives: the release
//! workflow's `elephc bridges pack`.
//!
//! Called from:
//! - `crate::bundles::command` (`elephc bridges pack`), and the bundle tests.
//!
//! Key details:
//! - Every archive this compiler expects for the target must be present and non-empty, or
//!   packing fails naming the missing ones: a release cannot publish a bundle that lacks a
//!   bridge the compiler advertises for that target.
//! - The tar is deterministic (sorted entries, zero timestamps and owners, fixed modes), so
//!   packing the same files twice gives the same bytes.

use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use flate2::write::GzEncoder;
use flate2::Compression;
use sha2::{Digest, Sha256};

use super::manifest::{Manifest, ManifestBridge, ManifestFile, FORMAT};
use super::{BundleError, BundleErrorKind};
use crate::codegen::platform::Target;

/// What `pack` wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Packed {
    /// The bundle file.
    pub(crate) bundle: PathBuf,
    /// Its size in bytes.
    pub(crate) size: u64,
    /// Its SHA-256.
    pub(crate) sha256: String,
}

/// Packs the bundle of `target` from the archives in `archives`, with the notice directories
/// `notices` (each `(name, directory)` lands under `notices/<name>/`), into `out_dir`.
pub(crate) fn pack(
    target: Target,
    archives: &Path,
    notices: &[(String, PathBuf)],
    out_dir: &Path,
) -> Result<Packed, BundleError> {
    let expected = crate::linker::bundle_archives(target);
    let missing: Vec<&str> = expected
        .iter()
        .map(|archive| archive.file_name.as_str())
        .filter(|file| {
            fs::metadata(archives.join(file)).map(|metadata| !metadata.is_file() || metadata.len() == 0).unwrap_or(true)
        })
        .collect();
    if !missing.is_empty() {
        return Err(BundleError::new(
            BundleErrorKind::Io,
            format!(
                "cannot pack the {} bundle: '{}' lacks {}",
                target.as_str(),
                archives.display(),
                missing.join(", ")
            ),
        ));
    }

    // (path in the bundle, source file), sorted by path.
    let mut sources: Vec<(String, PathBuf)> = expected
        .iter()
        .map(|archive| (format!("lib/{}", archive.file_name), archives.join(&archive.file_name)))
        .collect();
    for (name, directory) in notices {
        collect_notices(directory, &format!("notices/{name}"), &mut sources)?;
    }
    sources.sort();
    sources.dedup_by(|a, b| a.0 == b.0);

    let mut files = Vec::with_capacity(sources.len());
    for (path, source) in &sources {
        super::manifest::check_path(path)?;
        let (size, sha256) = hash_file(source)?;
        files.push(ManifestFile { path: path.clone(), size, sha256 });
    }
    let manifest = Manifest {
        format: FORMAT,
        elephc_version: super::version().to_string(),
        compiler_build_id: super::build_id().to_string(),
        target: target.as_str().to_string(),
        bridges: expected
            .iter()
            .map(|archive| ManifestBridge {
                bridge: archive.bridge.to_string(),
                lib_name: archive.lib_name.to_string(),
                archive: format!("lib/{}", archive.file_name),
                native_packages: archive.native_packages.iter().map(|name| name.to_string()).collect(),
            })
            .collect(),
        files,
    };

    fs::create_dir_all(out_dir).map_err(|error| BundleError::io("create", out_dir, error))?;
    let bundle = out_dir.join(super::bundle_file_name(target));
    let partial = out_dir.join(format!("{}.partial", super::bundle_file_name(target)));
    let _ = fs::remove_file(&partial);
    write_tar(&partial, &super::bundle_root_name(target), &manifest, &sources)?;
    fs::rename(&partial, &bundle).map_err(|error| BundleError::io("publish", &bundle, error))?;
    let (size, sha256) = hash_file(&bundle)?;
    let sums = out_dir.join(format!("{}.sha256", super::bundle_file_name(target)));
    fs::write(&sums, format!("{sha256}  {}\n", super::bundle_file_name(target)))
        .map_err(|error| BundleError::io("write", &sums, error))?;
    Ok(Packed { bundle, size, sha256 })
}

/// Adds every regular file under `directory` as `<prefix>/<relative path>`.
fn collect_notices(directory: &Path, prefix: &str, sources: &mut Vec<(String, PathBuf)>) -> Result<(), BundleError> {
    let mut entries: Vec<_> = fs::read_dir(directory)
        .map_err(|error| BundleError::io("read", directory, error))?
        .collect::<Result<_, _>>()
        .map_err(|error| BundleError::io("read", directory, error))?;
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        let kind = entry.file_type().map_err(|error| BundleError::io("inspect", &path, error))?;
        if kind.is_dir() {
            collect_notices(&path, &format!("{prefix}/{name}"), sources)?;
        } else if kind.is_file() {
            sources.push((format!("{prefix}/{name}"), path));
        }
    }
    Ok(())
}

/// Writes the gzip tar: the root directory, `manifest.json`, then the files in order.
fn write_tar(destination: &Path, root: &str, manifest: &Manifest, sources: &[(String, PathBuf)]) -> Result<(), BundleError> {
    let file = File::create(destination).map_err(|error| BundleError::io("create", destination, error))?;
    let mut builder = tar::Builder::new(GzEncoder::new(file, Compression::best()));
    builder.mode(tar::HeaderMode::Deterministic);
    let mut directory = tar::Header::new_ustar();
    directory.set_entry_type(tar::EntryType::Directory);
    directory.set_mode(0o755);
    directory.set_size(0);
    directory.set_mtime(0);
    directory.set_uid(0);
    directory.set_gid(0);
    builder
        .append_data(&mut directory, format!("{root}/"), std::io::empty())
        .map_err(|error| BundleError::io("write", destination, error))?;
    let manifest_bytes = manifest.to_json();
    append_file(&mut builder, &format!("{root}/manifest.json"), &mut manifest_bytes.as_slice(), manifest_bytes.len() as u64, destination)?;
    for (path, source) in sources {
        let mut input = File::open(source).map_err(|error| BundleError::io("open", source, error))?;
        let size = input.metadata().map_err(|error| BundleError::io("inspect", source, error))?.len();
        append_file(&mut builder, &format!("{root}/{path}"), &mut input, size, destination)?;
    }
    let encoder = builder.into_inner().map_err(|error| BundleError::io("write", destination, error))?;
    let mut file = encoder.finish().map_err(|error| BundleError::io("write", destination, error))?;
    file.flush().map_err(|error| BundleError::io("flush", destination, error))?;
    file.sync_all().map_err(|error| BundleError::io("flush", destination, error))
}

/// Appends one regular file entry with fixed metadata.
fn append_file<W: Write>(
    builder: &mut tar::Builder<W>,
    path: &str,
    data: &mut impl Read,
    size: u64,
    destination: &Path,
) -> Result<(), BundleError> {
    let mut header = tar::Header::new_ustar();
    header.set_entry_type(tar::EntryType::Regular);
    header.set_mode(0o644);
    header.set_size(size);
    header.set_mtime(0);
    header.set_uid(0);
    header.set_gid(0);
    builder
        .append_data(&mut header, path, data)
        .map_err(|error| BundleError::io("write", destination, error))
}

/// The size and SHA-256 of the file at `path`.
pub(crate) fn hash_file(path: &Path) -> Result<(u64, String), BundleError> {
    let mut file = File::open(path).map_err(|error| BundleError::io("open", path, error))?;
    let mut hasher = Sha256::new();
    let mut size = 0_u64;
    let mut buffer = vec![0_u8; 256 * 1024];
    loop {
        let read = file.read(&mut buffer).map_err(|error| BundleError::io("read", path, error))?;
        if read == 0 {
            break;
        }
        size += read as u64;
        hasher.update(&buffer[..read]);
    }
    Ok((size, super::transport::hex(&hasher.finalize())))
}
