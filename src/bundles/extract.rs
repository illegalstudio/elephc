//! Purpose:
//! Reads a bridge bundle: its manifest alone, or the whole bundle into a staging directory with
//! every file checked against the manifest.
//!
//! Called from:
//! - `crate::bundles::fetch` (installation) and `crate::bundles::index` (release index).
//!
//! Key details:
//! - The bundle is a gzip tar with one top-level directory whose first file is
//!   `manifest.json`. Every later regular file must be declared by the manifest, appear once,
//!   and have the declared size and SHA-256; directory entries are skipped and any other
//!   entry type (links, devices) is refused. Every declared file must be present.
//! - Files are created new, owner-writable and world-readable, never executable.

use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};

use flate2::read::GzDecoder;
use sha2::{Digest, Sha256};

use super::manifest::{self, Manifest, MAX_MANIFEST_BYTES};
use super::BundleError;

/// Reads only the manifest of the bundle at `bundle`.
pub(crate) fn read_manifest(bundle: &Path) -> Result<Manifest, BundleError> {
    let file = File::open(bundle).map_err(|error| BundleError::io("open", bundle, error))?;
    let mut archive = tar::Archive::new(GzDecoder::new(file));
    let mut entries = archive
        .entries()
        .map_err(|error| BundleError::corrupt(format!("'{}' is not a bundle: {error}", bundle.display())))?;
    let mut root = None;
    first_manifest(&mut entries, &mut root, bundle)
}

/// Extracts the bundle at `bundle` into `destination`, which must not exist, and returns its
/// manifest. On failure `destination` may hold a partial tree for the caller to remove.
pub(crate) fn extract(bundle: &Path, destination: &Path) -> Result<Manifest, BundleError> {
    let file = File::open(bundle).map_err(|error| BundleError::io("open", bundle, error))?;
    let mut archive = tar::Archive::new(GzDecoder::new(file));
    let mut entries = archive
        .entries()
        .map_err(|error| BundleError::corrupt(format!("'{}' is not a bundle: {error}", bundle.display())))?;
    let mut root = None;
    let manifest = first_manifest(&mut entries, &mut root, bundle)?;
    fs::create_dir(destination).map_err(|error| BundleError::io("create", destination, error))?;
    fs::write(destination.join("manifest.json"), manifest.to_json())
        .map_err(|error| BundleError::io("write", &destination.join("manifest.json"), error))?;

    let mut seen = BTreeSet::new();
    for entry in entries {
        let mut entry = entry.map_err(|error| corrupt_entry(bundle, error))?;
        let kind = entry.header().entry_type();
        let raw = entry.path().map_err(|error| corrupt_entry(bundle, error))?.into_owned();
        if kind.is_dir() {
            relative_components(&raw, &mut root, bundle)?;
            continue;
        }
        let path = relative_path(&raw, &mut root, bundle)?;
        if !kind.is_file() {
            return Err(BundleError::corrupt(format!("'{path}' in the bundle is not a regular file")));
        }
        let declared = manifest
            .file(&path)
            .ok_or_else(|| BundleError::corrupt(format!("the bundle holds '{path}', which its manifest does not declare")))?;
        if !seen.insert(path.clone()) {
            return Err(BundleError::corrupt(format!("the bundle holds '{path}' twice")));
        }
        if entry.size() != declared.size {
            return Err(BundleError::corrupt(format!(
                "'{path}' has {} bytes, the manifest declares {}",
                entry.size(),
                declared.size
            )));
        }
        let target = destination.join(&path);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| BundleError::io("create", parent, error))?;
        }
        let digest = write_hashed(&mut entry, &target, declared.size)?;
        if digest != declared.sha256 {
            return Err(BundleError::corrupt(format!("'{path}' does not match its SHA-256 in the manifest")));
        }
    }
    let missing: Vec<&str> = manifest
        .files
        .iter()
        .map(|file| file.path.as_str())
        .filter(|path| !seen.contains(*path))
        .collect();
    if !missing.is_empty() {
        return Err(BundleError::corrupt(format!("the bundle lacks {}", missing.join(", "))));
    }
    Ok(manifest)
}

/// Reads the first file entry, which must be `<root>/manifest.json`, skipping the root's own
/// directory entry.
fn first_manifest<R: Read>(
    entries: &mut tar::Entries<'_, R>,
    root: &mut Option<String>,
    bundle: &Path,
) -> Result<Manifest, BundleError> {
    for entry in entries.by_ref() {
        let mut entry = entry.map_err(|error| corrupt_entry(bundle, error))?;
        let raw = entry.path().map_err(|error| corrupt_entry(bundle, error))?.into_owned();
        if entry.header().entry_type().is_dir() {
            relative_components(&raw, root, bundle)?;
            continue;
        }
        let path = relative_path(&raw, root, bundle)?;
        if path != "manifest.json" || !entry.header().entry_type().is_file() {
            break;
        }
        if entry.size() > MAX_MANIFEST_BYTES {
            return Err(BundleError::corrupt("the bundle manifest is too large"));
        }
        let mut bytes = Vec::new();
        entry
            .read_to_end(&mut bytes)
            .map_err(|error| corrupt_entry(bundle, error))?;
        return Manifest::parse(&bytes);
    }
    Err(BundleError::corrupt(format!(
        "'{}' does not start with a manifest.json",
        bundle.display()
    )))
}

/// The path of a file entry below the top-level directory, `/`-separated and checked against
/// the allowed bundle paths.
fn relative_path(raw: &Path, root: &mut Option<String>, bundle: &Path) -> Result<String, BundleError> {
    let path = relative_components(raw, root, bundle)?;
    if path.is_empty() || path == "manifest.json" {
        return Ok(path);
    }
    manifest::check_path(&path)?;
    Ok(path)
}

/// The path of any entry below the top-level directory, `/`-separated, after checking that it
/// sits under the bundle's single root and has only plain components.
fn relative_components(raw: &Path, root: &mut Option<String>, bundle: &Path) -> Result<String, BundleError> {
    let mut components = raw.components();
    let first = match components.next() {
        Some(Component::Normal(name)) => name.to_string_lossy().into_owned(),
        _ => return Err(BundleError::corrupt(format!("'{}' holds an unsafe path", bundle.display()))),
    };
    match root {
        Some(existing) if *existing != first => {
            return Err(BundleError::corrupt(format!(
                "'{}' has more than one top-level directory",
                bundle.display()
            )))
        }
        Some(_) => {}
        None => *root = Some(first),
    }
    let mut parts = Vec::new();
    for component in components {
        match component {
            Component::Normal(name) => parts.push(name.to_string_lossy().into_owned()),
            _ => return Err(BundleError::corrupt(format!("'{}' holds an unsafe path", bundle.display()))),
        }
    }
    Ok(parts.join("/"))
}

/// Copies exactly `size` bytes of `reader` into a new file at `target` and returns their
/// SHA-256.
fn write_hashed(reader: &mut impl Read, target: &PathBuf, size: u64) -> Result<String, BundleError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o644);
    }
    let mut output = options.open(target).map_err(|error| BundleError::io("create", target, error))?;
    let mut hasher = Sha256::new();
    let mut remaining = size;
    let mut buffer = vec![0_u8; 256 * 1024];
    while remaining > 0 {
        let want = buffer.len().min(remaining as usize);
        let read = reader
            .read(&mut buffer[..want])
            .map_err(|error| BundleError::corrupt(format!("reading '{}' from the bundle failed: {error}", target.display())))?;
        if read == 0 {
            return Err(BundleError::corrupt(format!("'{}' is truncated in the bundle", target.display())));
        }
        hasher.update(&buffer[..read]);
        output.write_all(&buffer[..read]).map_err(|error| BundleError::io("write", target, error))?;
        remaining -= read as u64;
    }
    output.sync_all().map_err(|error| BundleError::io("flush", target, error))?;
    Ok(super::transport::hex(&hasher.finalize()))
}

/// A corrupt-bundle error for a tar read failure.
fn corrupt_entry(bundle: &Path, error: impl std::fmt::Display) -> BundleError {
    BundleError::corrupt(format!("cannot read '{}': {error}", bundle.display()))
}
