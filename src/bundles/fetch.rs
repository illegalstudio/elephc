//! Purpose:
//! Finds the installed bridge bundle of a target in the cache, or downloads, verifies and
//! installs it; prunes bundles of other versions.
//!
//! Called from:
//! - `crate::linker::locator` (lazily, the first time a compilation needs a bridge),
//!   `crate::api::Compiler::fetch_bridges`, and `elephc bridges fetch|prune`.
//!
//! Key details:
//! - An installed bundle is `<cache>/v<version>/<target>/` with `manifest.json`, the files it
//!   lists and a `receipt.json` written last. Checking one costs a manifest parse and a size
//!   check per file; the digests were checked once, during installation.
//! - Installation runs under an advisory lock per version and target, downloads into
//!   `<cache>/downloads/`, extracts into a staging directory beside the final one and renames
//!   it into place, so a reader never sees a partial bundle.
//! - Every installation also holds the cache-wide lock shared, and pruning holds it
//!   exclusively, so a prune never removes what a fetch in another process is writing.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::index::{IndexEntry, ReleaseIndex, MAX_INDEX_BYTES};
use super::manifest::{Manifest, MAX_MANIFEST_BYTES};
use super::{BundleError, BundleErrorKind, BundleSettings};
use crate::codegen::platform::Target;

/// The receipt that marks a completely installed bundle.
const RECEIPT: &str = "receipt.json";

/// How long to wait for another process installing the same bundle.
const LOCK_TIMEOUT: Duration = Duration::from_secs(60 * 60);

/// How long `prune` waits for installations in other processes to finish.
const PRUNE_LOCK_TIMEOUT: Duration = Duration::from_secs(60);

/// Takes the cache-wide lock, shared for an installation and exclusive for a prune, waiting
/// at most `timeout`. The lock is released when the returned file is closed.
///
/// An installation writes into `downloads/` and a staging directory before it renames the
/// bundle into place; a prune that removed either under it would break the installation.
pub(super) fn cache_lock(settings: &BundleSettings, exclusive: bool, timeout: Duration) -> Result<fs::File, BundleError> {
    let locks = settings.cache_root.join("locks");
    fs::create_dir_all(&locks).map_err(|error| BundleError::io("create", &locks, error))?;
    let path = locks.join("cache.lock");
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(&path)
        .map_err(|error| BundleError::io("open", &path, error))?;
    let started = Instant::now();
    loop {
        let attempt = if exclusive { file.try_lock() } else { file.try_lock_shared() };
        match attempt {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if started.elapsed() < timeout => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(fs::TryLockError::WouldBlock) => {
                return Err(BundleError::new(
                    BundleErrorKind::Io,
                    format!(
                        "the bridge cache '{}' stayed busy for {}s: another elephc process is \
                         installing a bundle there; try again once it finishes",
                        settings.cache_root.display(),
                        timeout.as_secs()
                    ),
                ));
            }
            Err(fs::TryLockError::Error(error)) => return Err(BundleError::io("lock", &path, error)),
        }
    }
}

/// The directory an installed bundle of `target` lives in.
fn install_dir(settings: &BundleSettings, target: Target) -> PathBuf {
    settings
        .cache_root
        .join(format!("v{}", super::version()))
        .join(target.as_str())
}

/// The `lib/` directory of the installed bundle of `target`, when a complete one for this
/// compiler is in the cache.
pub(crate) fn installed_lib_dir(target: Target, settings: &BundleSettings) -> Option<PathBuf> {
    let dir = install_dir(settings, target);
    is_installed(&dir, target).then(|| dir.join("lib"))
}

/// Whether `dir` holds a complete bundle of `target` for this compiler.
fn is_installed(dir: &Path, target: Target) -> bool {
    if !dir.join(RECEIPT).is_file() {
        return false;
    }
    let Ok(bytes) = read_bounded(&dir.join("manifest.json"), MAX_MANIFEST_BYTES) else {
        return false;
    };
    let Ok(manifest) = Manifest::parse(&bytes) else {
        return false;
    };
    if manifest
        .check_matches(target.as_str(), &super::expected_archives(target))
        .is_err()
    {
        return false;
    }
    manifest.files.iter().all(|file| {
        fs::symlink_metadata(dir.join(&file.path))
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() == file.size)
    })
}

/// The `lib/` directory of the bundle of `target`, installing it first when it is not cached
/// and `settings` allow downloads.
pub(crate) fn ensure(target: Target, settings: &BundleSettings) -> Result<PathBuf, BundleError> {
    if let Some(lib) = installed_lib_dir(target, settings) {
        return Ok(lib);
    }
    if settings.offline {
        return Err(BundleError::new(
            BundleErrorKind::NotCached,
            format!(
                "the elephc {} bridge bundle for {} is not in the cache '{}' and downloads are off",
                super::version(),
                target.as_str(),
                settings.cache_root.display()
            ),
        )
        .with_recovery(format!("elephc bridges fetch --target {}", target.as_str())));
    }
    let _cache = cache_lock(settings, false, LOCK_TIMEOUT)?;
    let locks = settings.cache_root.join("locks");
    let lock_path = locks.join(format!("v{}-{}.lock", super::version(), target.as_str()));
    let _lock = crate::native_deps::cache::acquire_lock(&lock_path, "bridges fetch", LOCK_TIMEOUT)
        .map_err(|error| BundleError::new(BundleErrorKind::Io, error.to_string()))?;
    // Another process may have installed it while this one waited.
    if let Some(lib) = installed_lib_dir(target, settings) {
        return Ok(lib);
    }
    let entry = release_entry(target, settings)?;
    let downloads = settings.cache_root.join("downloads");
    fs::create_dir_all(&downloads).map_err(|error| BundleError::io("create", &downloads, error))?;
    let download = downloads.join(format!("{}.{}", entry.file, unique_suffix()));
    let result = install_from(&download, &entry, target, settings);
    let _ = fs::remove_file(&download);
    result
}

/// Downloads the bundle described by `entry` to `download` and installs it.
fn install_from(download: &Path, entry: &IndexEntry, target: Target, settings: &BundleSettings) -> Result<PathBuf, BundleError> {
    let url = settings.asset_url(&entry.file);
    let fetched = super::transport::fetch(&url, download, entry.size)?;
    if fetched.size != entry.size || fetched.sha256 != entry.sha256 {
        return Err(BundleError::corrupt(format!(
            "'{url}' does not match the release index ({} bytes, SHA-256 {}; expected {} bytes, {})",
            fetched.size, fetched.sha256, entry.size, entry.sha256
        )));
    }
    let final_dir = install_dir(settings, target);
    let parent = final_dir.parent().expect("an install directory has a parent");
    fs::create_dir_all(parent).map_err(|error| BundleError::io("create", parent, error))?;
    let staging = parent.join(format!(".staging-{}-{}", target.as_str(), unique_suffix()));
    let installed = (|| {
        let manifest = super::extract::extract(download, &staging)?;
        manifest.check_matches(target.as_str(), &super::expected_archives(target))?;
        let receipt = serde_json::json!({ "bundle": entry.file, "sha256": entry.sha256 });
        fs::write(staging.join(RECEIPT), format!("{receipt}\n"))
            .map_err(|error| BundleError::io("write", &staging.join(RECEIPT), error))?;
        if fs::symlink_metadata(&final_dir).is_ok() {
            let stale = parent.join(format!(".stale-{}-{}", target.as_str(), unique_suffix()));
            fs::rename(&final_dir, &stale).map_err(|error| BundleError::io("replace", &final_dir, error))?;
            let _ = fs::remove_dir_all(&stale);
        }
        fs::rename(&staging, &final_dir).map_err(|error| BundleError::io("install", &final_dir, error))?;
        Ok(final_dir.join("lib"))
    })();
    if installed.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    installed
}

/// The index entry of `target`'s bundle: from the index embedded in this build when there is
/// one, else from the release index next to the bundles. Refuses a release packed by another
/// compiler build before anything large is downloaded.
fn release_entry(target: Target, settings: &BundleSettings) -> Result<IndexEntry, BundleError> {
    let index = match super::index::embedded()? {
        Some(index) => index,
        None => download_index(settings)?,
    };
    if index.elephc_version != super::version() || index.compiler_build_id != super::build_id() {
        return Err(BundleError::mismatch(format!(
            "the published bridge bundles belong to elephc {} build {}, and this compiler is {} \
             build {}: it was built from other sources than that release, so no published bundle \
             matches it. Give the bridge archives explicitly (built from the same sources), or \
             build the compiler from its source tree, which builds them on demand.",
            index.elephc_version,
            index.compiler_build_id,
            super::version(),
            super::build_id()
        )));
    }
    let entry = index.bundles.get(target.as_str()).cloned().ok_or_else(|| {
        BundleError::new(
            BundleErrorKind::Unavailable,
            format!("elephc {} publishes no bridge bundle for {}", super::version(), target.as_str()),
        )
    })?;
    // The name is joined onto the download directory and the mirror's URL, so anything but
    // the bundle's own file name could read or write outside them.
    let expected = super::bundle_file_name(target);
    if entry.file != expected {
        return Err(BundleError::corrupt(format!(
            "the bridge bundle index names '{}' for {}, not '{expected}'",
            entry.file,
            target.as_str()
        )));
    }
    Ok(entry)
}

/// Downloads and parses the release index.
fn download_index(settings: &BundleSettings) -> Result<ReleaseIndex, BundleError> {
    let downloads = settings.cache_root.join("downloads");
    fs::create_dir_all(&downloads).map_err(|error| BundleError::io("create", &downloads, error))?;
    let path = downloads.join(format!("{}.{}", super::index_file_name(), unique_suffix()));
    let url = settings.asset_url(&super::index_file_name());
    let result = super::transport::fetch(&url, &path, MAX_INDEX_BYTES).and_then(|_| {
        let bytes = fs::read(&path).map_err(|error| BundleError::io("read", &path, error))?;
        ReleaseIndex::parse(&bytes)
    });
    let _ = fs::remove_file(&path);
    result.map_err(|mut error| {
        if error.kind == BundleErrorKind::Unavailable {
            error.message = format!(
                "no bridge bundles are published for elephc {} at '{}' ({})",
                super::version(),
                settings.base_url,
                error.message
            );
        }
        error
    })
}

/// Removes installed bundles of other versions, leftover downloads and staging directories;
/// returns what was removed. Waits for installations in progress to finish first.
pub(crate) fn prune(settings: &BundleSettings) -> Result<Vec<PathBuf>, BundleError> {
    prune_within(settings, PRUNE_LOCK_TIMEOUT)
}

/// [`prune`], waiting at most `timeout` for the cache-wide lock.
pub(super) fn prune_within(settings: &BundleSettings, timeout: Duration) -> Result<Vec<PathBuf>, BundleError> {
    let mut removed = Vec::new();
    let current = format!("v{}", super::version());
    match fs::symlink_metadata(&settings.cache_root) {
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(removed),
        _ => {}
    }
    let _cache = cache_lock(settings, true, timeout)?;
    let entries = match fs::read_dir(&settings.cache_root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(removed),
        Err(error) => return Err(BundleError::io("read", &settings.cache_root, error)),
    };
    for entry in entries.flatten() {
        // Only directories this cache creates are removed: the root may be a shared directory
        // (`ELEPHC_BRIDGE_CACHE=$HOME/.cache`) holding other programs' files. `file_type` does
        // not follow links, so a link is never taken for a directory.
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let stale_version = is_version_directory_name(&name) && name != current;
        if stale_version || name == "downloads" {
            fs::remove_dir_all(&path).map_err(|error| BundleError::io("remove", &path, error))?;
            removed.push(path);
        } else if name == current {
            for inner in fs::read_dir(&path).map_err(|error| BundleError::io("read", &path, error))?.flatten() {
                // Staging and replaced installations are dot directories; a dot file such as
                // macOS's `.DS_Store` is not ours and would make `remove_dir_all` fail.
                let is_dir = inner.file_type().is_ok_and(|kind| kind.is_dir());
                if is_dir && inner.file_name().to_string_lossy().starts_with('.') {
                    let inner_path = inner.path();
                    fs::remove_dir_all(&inner_path).map_err(|error| BundleError::io("remove", &inner_path, error))?;
                    removed.push(inner_path);
                }
            }
        }
    }
    Ok(removed)
}

/// Whether `name` is a version directory of this cache: `v` and a `major.minor.patch` version,
/// optionally followed by a pre-release or build suffix (`v0.21.0`, `v1.0.0-rc.1`).
pub(super) fn is_version_directory_name(name: &str) -> bool {
    let Some(version) = name.strip_prefix('v') else {
        return false;
    };
    let core = version.split(['-', '+']).next().unwrap_or_default();
    let numbers: Vec<&str> = core.split('.').collect();
    numbers.len() == 3
        && numbers.iter().all(|number| !number.is_empty() && number.bytes().all(|byte| byte.is_ascii_digit()))
        && version.bytes().all(|byte| byte.is_ascii_alphanumeric() || b".-+".contains(&byte))
}

/// Reads at most `limit` bytes of `path`, failing when it is larger.
fn read_bounded(path: &Path, limit: u64) -> Result<Vec<u8>, BundleError> {
    let metadata = fs::metadata(path).map_err(|error| BundleError::io("inspect", path, error))?;
    if metadata.len() > limit {
        return Err(BundleError::corrupt(format!("'{}' is too large", path.display())));
    }
    fs::read(path).map_err(|error| BundleError::io("read", path, error))
}

/// A suffix unique to this process and moment, for temporary names.
fn unique_suffix() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
    format!("{}-{nanos}", std::process::id())
}
