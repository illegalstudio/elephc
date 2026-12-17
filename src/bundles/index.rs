//! Purpose:
//! The release index `elephc-bridges-v<version>.json`: the compiler build the bundles belong to
//! and each bundle's file name, size and SHA-256, plus the `SHA256SUMS` text for humans.
//!
//! Called from:
//! - `crate::bundles::command` (`elephc bridges index`, run by the release workflow) and
//!   `crate::bundles::fetch` (the trust anchor before a download).
//!
//! Key details:
//! - A published crate may embed the index: `build.rs` copies `release/bridge-bundles.json`
//!   into the build when the release provides it, and the embedded index then wins over the
//!   downloaded one; an embedded index that does not parse is an error, never skipped. A
//!   checkout has no such file and fetches the index from the release.
//! - The index's compiler build id is what tells a compiler, before it downloads anything,
//!   whether the release's bundles were packed by a compiler built from the same sources.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use super::manifest::FORMAT;
use super::BundleError;

/// The largest index accepted, in bytes.
pub(crate) const MAX_INDEX_BYTES: u64 = 256 * 1024;

/// The index of one release's bundles.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ReleaseIndex {
    /// Always the manifest [`FORMAT`].
    pub(crate) format: u32,
    /// The released elephc version.
    pub(crate) elephc_version: String,
    /// The source identity of the released compiler.
    pub(crate) compiler_build_id: String,
    /// The bundles by PHP target name.
    pub(crate) bundles: BTreeMap<String, IndexEntry>,
}

/// One bundle of the index.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct IndexEntry {
    /// The bundle's file name.
    pub(crate) file: String,
    /// Its exact size in bytes.
    pub(crate) size: u64,
    /// Its SHA-256.
    pub(crate) sha256: String,
}

impl ReleaseIndex {
    /// Parses an index and checks its format.
    pub(crate) fn parse(bytes: &[u8]) -> Result<Self, BundleError> {
        let index: ReleaseIndex = serde_json::from_slice(bytes)
            .map_err(|error| BundleError::corrupt(format!("the bridge bundle index is not valid: {error}")))?;
        if index.format != FORMAT {
            return Err(BundleError::corrupt(format!(
                "the bridge bundle index has format {}, this compiler reads format {FORMAT}",
                index.format
            )));
        }
        Ok(index)
    }

    /// Builds the index of the bundles at `bundles`, which must all come from one compiler
    /// build, and the matching `SHA256SUMS` text.
    pub(crate) fn from_bundles(bundles: &[PathBuf]) -> Result<(Self, String), BundleError> {
        let mut index = ReleaseIndex {
            format: FORMAT,
            elephc_version: super::version().to_string(),
            compiler_build_id: super::build_id().to_string(),
            bundles: BTreeMap::new(),
        };
        let mut sums = String::new();
        for bundle in bundles {
            let manifest = super::extract::read_manifest(bundle)?;
            if manifest.elephc_version != index.elephc_version || manifest.compiler_build_id != index.compiler_build_id {
                return Err(BundleError::mismatch(format!(
                    "'{}' was packed by elephc {} build {}, not by this compiler ({} build {})",
                    bundle.display(),
                    manifest.elephc_version,
                    manifest.compiler_build_id,
                    index.elephc_version,
                    index.compiler_build_id
                )));
            }
            let file = file_name(bundle)?;
            let (size, sha256) = super::pack::hash_file(bundle)?;
            sums.push_str(&format!("{sha256}  {file}\n"));
            if index
                .bundles
                .insert(manifest.target.clone(), IndexEntry { file, size, sha256 })
                .is_some()
            {
                return Err(BundleError::corrupt(format!("two bundles target {}", manifest.target)));
            }
        }
        Ok((index, sums))
    }

    /// Serializes the index as pretty JSON with a trailing newline.
    pub(crate) fn to_json(&self) -> Vec<u8> {
        let mut bytes = serde_json::to_vec_pretty(self).expect("an index serializes");
        bytes.push(b'\n');
        bytes
    }
}

/// The index embedded in this build, if the release provided one. An embedded index that
/// does not parse is an error, never a reason to trust a downloaded one instead.
pub(crate) fn embedded() -> Result<Option<ReleaseIndex>, BundleError> {
    embedded_from(include_str!(concat!(env!("OUT_DIR"), "/bridge_bundle_index.json")))
}

/// Parses the embedded index `text`: `None` when the build embedded nothing (empty text), an
/// error naming the embedded index when the text is not a valid index.
pub(super) fn embedded_from(text: &str) -> Result<Option<ReleaseIndex>, BundleError> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    ReleaseIndex::parse(text.as_bytes()).map(Some).map_err(|error| {
        BundleError::corrupt(format!("the bridge bundle index embedded in this compiler is unusable: {}", error.message))
    })
}

/// The final component of `path` as UTF-8.
fn file_name(path: &Path) -> Result<String, BundleError> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_string)
        .ok_or_else(|| BundleError::corrupt(format!("'{}' has no file name", path.display())))
}
