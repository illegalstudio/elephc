//! Purpose:
//! The `manifest.json` at the root of a bridge bundle: which compiler build and target it is
//! for, which bridge archives it carries, and the exact size and SHA-256 of every file.
//!
//! Called from:
//! - `crate::bundles::pack` (written), `crate::bundles::extract` and `crate::bundles::fetch`
//!   (read and validated), `crate::bundles::index` (read from a packed bundle).
//!
//! Key details:
//! - Format version 1. A reader refuses any other format, another elephc version, another
//!   compiler build or another target, so a bundle can never feed a compiler it was not
//!   packed for.
//! - Paths are relative, `/`-separated, under `lib/` or `notices/`, without `.` or `..`
//!   components; every bridge archive is also listed in `files`.

use std::collections::BTreeSet;

use serde::{Deserialize, Serialize};

use super::BundleError;

/// The manifest format this compiler writes and reads.
pub const FORMAT: u32 = 1;

/// The largest manifest accepted, in bytes.
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// The largest single file a bundle may declare.
const MAX_FILE_BYTES: u64 = 2 * 1024 * 1024 * 1024;

/// The largest total a bundle may declare.
const MAX_TOTAL_BYTES: u64 = 16 * 1024 * 1024 * 1024;

/// The most files a bundle may declare.
const MAX_FILES: usize = 4096;

/// The manifest of one bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Manifest {
    /// Always [`FORMAT`].
    pub format: u32,
    /// The elephc version that packed the bundle.
    pub elephc_version: String,
    /// The source identity of that compiler (`ELEPHC_RUNTIME_BUILD_ID`).
    pub compiler_build_id: String,
    /// The PHP target name, such as `linux-x86_64`.
    pub target: String,
    /// The bridge archives, in the compiler's table order.
    pub bridges: Vec<ManifestBridge>,
    /// Every file of the bundle except the manifest itself, sorted by path.
    pub files: Vec<ManifestFile>,
}

/// One bridge archive of a bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestBridge {
    /// The `--with-<name>` suffix.
    pub bridge: String,
    /// The linker library name.
    pub lib_name: String,
    /// The archive's path in the bundle, `lib/<file>`.
    pub archive: String,
    /// The managed native packages a program linking the bridge also needs.
    pub native_packages: Vec<String>,
}

/// One file of a bundle.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManifestFile {
    /// The path in the bundle.
    pub path: String,
    /// The exact size in bytes.
    pub size: u64,
    /// The lowercase hexadecimal SHA-256.
    pub sha256: String,
}

impl Manifest {
    /// Parses a manifest and checks its shape (format, paths, bounds), without comparing it to
    /// this compiler.
    pub fn parse(bytes: &[u8]) -> Result<Self, BundleError> {
        let manifest: Manifest = serde_json::from_slice(bytes)
            .map_err(|error| BundleError::corrupt(format!("the bundle manifest is not valid: {error}")))?;
        manifest.check_shape()?;
        Ok(manifest)
    }

    /// Serializes the manifest as pretty JSON with a trailing newline.
    pub fn to_json(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("a manifest serializes");
        bytes.push(b'\n');
        bytes
    }

    /// Checks the format, the paths, the bounds and that every bridge archive is a listed file.
    fn check_shape(&self) -> Result<(), BundleError> {
        if self.format != FORMAT {
            return Err(BundleError::corrupt(format!(
                "the bundle manifest has format {}, this compiler reads format {FORMAT}",
                self.format
            )));
        }
        if self.files.len() > MAX_FILES {
            return Err(BundleError::corrupt("the bundle manifest lists too many files"));
        }
        let mut paths = BTreeSet::new();
        let mut total: u64 = 0;
        for file in &self.files {
            check_path(&file.path)?;
            if !paths.insert(file.path.as_str()) {
                return Err(BundleError::corrupt(format!("the bundle manifest lists '{}' twice", file.path)));
            }
            if file.size > MAX_FILE_BYTES {
                return Err(BundleError::corrupt(format!("'{}' is larger than a bundle file may be", file.path)));
            }
            total = total.saturating_add(file.size);
            if file.sha256.len() != 64 || !file.sha256.bytes().all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase()) {
                return Err(BundleError::corrupt(format!("'{}' has a malformed SHA-256", file.path)));
            }
        }
        if total > MAX_TOTAL_BYTES {
            return Err(BundleError::corrupt("the bundle manifest declares more data than a bundle may hold"));
        }
        for bridge in &self.bridges {
            if !bridge.archive.starts_with("lib/") || !paths.contains(bridge.archive.as_str()) {
                return Err(BundleError::corrupt(format!(
                    "bridge {} names '{}', which is not a file of the bundle",
                    bridge.bridge, bridge.archive
                )));
            }
        }
        Ok(())
    }

    /// Checks that the manifest was packed by this compiler build for `target`, and that it
    /// carries every archive this compiler expects for that target.
    pub fn check_matches(&self, target: &str, expected_archives: &[String]) -> Result<(), BundleError> {
        if self.elephc_version != super::version() {
            return Err(BundleError::mismatch(format!(
                "the bundle is for elephc {}, this compiler is {}",
                self.elephc_version,
                super::version()
            )));
        }
        if self.compiler_build_id != super::build_id() {
            return Err(BundleError::mismatch(format!(
                "the bundle was packed by compiler build {}, this compiler is build {}",
                self.compiler_build_id,
                super::build_id()
            )));
        }
        if self.target != target {
            return Err(BundleError::mismatch(format!(
                "the bundle is for target {}, not {target}",
                self.target
            )));
        }
        let carried: BTreeSet<&str> = self.bridges.iter().map(|bridge| bridge.archive.as_str()).collect();
        let missing: Vec<&String> = expected_archives
            .iter()
            .filter(|file| !carried.contains(format!("lib/{file}").as_str()))
            .collect();
        if !missing.is_empty() {
            return Err(BundleError::corrupt(format!(
                "the bundle lacks {}",
                missing.iter().map(|file| file.as_str()).collect::<Vec<_>>().join(", ")
            )));
        }
        Ok(())
    }

    /// The declared file at `path`, if any.
    pub fn file(&self, path: &str) -> Option<&ManifestFile> {
        self.files.iter().find(|file| file.path == path)
    }
}

/// Accepts only `lib/...` and `notices/...` paths made of plain components.
pub fn check_path(path: &str) -> Result<(), BundleError> {
    let plain = !path.is_empty()
        && path.len() <= 1024
        && (path.starts_with("lib/") || path.starts_with("notices/"))
        && path.split('/').all(|component| {
            !component.is_empty()
                && component != "."
                && component != ".."
                && !component.contains('\\')
                && !component.contains('\0')
        });
    if plain {
        Ok(())
    } else {
        Err(BundleError::corrupt(format!("'{path}' is not an allowed bundle path")))
    }
}


