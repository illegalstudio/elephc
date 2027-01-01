//! Purpose:
//! Bridge bundles: one archive per target holding every bridge library a released compiler can
//! link, published with the release and fetched, verified and cached on demand.
//!
//! Called from:
//! - `crate::linker::locator` (resolution during a compilation), `crate::api` (bridge options
//!   and `Compiler::fetch_bridges`), and `crate::bundles::command` (`elephc bridges`).
//!
//! Key details:
//! - A bundle is tied to one compiler build: its manifest names the elephc version and the
//!   source identity (`ELEPHC_RUNTIME_BUILD_ID`) of the compiler that packed it, and a reader
//!   refuses any other. A compiler built from other sources than a release has no bundle.
//! - The trust anchor is the release index (`elephc-bridges-v<version>.json`): embedded in a
//!   published crate when the release provides it, otherwise fetched from the same location as
//!   the bundles. It gives each bundle's exact size and SHA-256, checked before extraction;
//!   extraction then checks every file against the manifest.
//! - Installed bundles live under `<cache>/v<version>/<target>/`, published by an atomic
//!   rename under an advisory lock, so concurrent compilers never see a partial bundle.

pub(crate) mod command;
mod extract;
mod fetch;
pub(crate) mod index;
pub(crate) mod manifest;
pub(crate) mod pack;
mod transport;

use std::fmt;
use std::path::PathBuf;

use crate::codegen::platform::Target;

pub(crate) use fetch::{ensure, installed_lib_dir, prune};

/// The compiler version bundles are published for.
pub(crate) fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}

/// The source identity of this compiler, recorded in every bundle it packs.
pub(crate) fn build_id() -> &'static str {
    env!("ELEPHC_RUNTIME_BUILD_ID")
}

/// The file name of the bundle for `target`: `elephc-bridges-v<version>-<target>.tar.gz`.
pub(crate) fn bundle_file_name(target: Target) -> String {
    format!("elephc-bridges-v{}-{}.tar.gz", version(), target.as_str())
}

/// The name of the top-level directory inside the bundle for `target`.
pub(crate) fn bundle_root_name(target: Target) -> String {
    format!("elephc-bridges-v{}-{}", version(), target.as_str())
}

/// The file name of the release index: `elephc-bridges-v<version>.json`.
pub(crate) fn index_file_name() -> String {
    format!("elephc-bridges-v{}.json", version())
}

/// The file name of the release checksum list: `elephc-bridges-v<version>-SHA256SUMS`.
pub(crate) fn sums_file_name() -> String {
    format!("elephc-bridges-v{}-SHA256SUMS", version())
}

/// The archive file names this compiler expects in the bundle of `target`.
pub(crate) fn expected_archives(target: Target) -> Vec<String> {
    crate::linker::bundle_archives(target)
        .into_iter()
        .map(|archive| archive.file_name)
        .collect()
}

/// Where bundles come from and where they are kept.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BundleSettings {
    /// The cache root holding installed bundles, downloads and locks.
    pub(crate) cache_root: PathBuf,
    /// The location of the release assets, without a trailing slash: `https://...` or
    /// `file:///...`.
    pub(crate) base_url: String,
    /// Whether a bundle that is not cached may be downloaded.
    pub(crate) offline: bool,
}

impl BundleSettings {
    /// Settings from the environment: `ELEPHC_BRIDGE_CACHE`, `ELEPHC_BRIDGE_BUNDLE_URL` and
    /// `ELEPHC_BRIDGE_OFFLINE` (any non-empty value other than `0`), else the defaults.
    pub(crate) fn from_environment() -> Self {
        let cache_root = std::env::var_os("ELEPHC_BRIDGE_CACHE")
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .unwrap_or_else(default_cache_root);
        let base_url = std::env::var("ELEPHC_BRIDGE_BUNDLE_URL")
            .ok()
            .filter(|value| !value.is_empty())
            .unwrap_or_else(default_base_url);
        let offline = std::env::var("ELEPHC_BRIDGE_OFFLINE")
            .is_ok_and(|value| !value.is_empty() && value != "0");
        Self { cache_root, base_url: base_url.trim_end_matches('/').to_string(), offline }
    }

    /// The URL of the release asset `file`.
    pub(crate) fn asset_url(&self, file: &str) -> String {
        format!("{}/{file}", self.base_url)
    }
}

/// The default cache root: `bridges/` under the elephc user cache.
pub(crate) fn default_cache_root() -> PathBuf {
    crate::runtime_cache::runtime_cache_dir().join("bridges")
}

/// The default asset location: this version's GitHub release.
pub(crate) fn default_base_url() -> String {
    format!("https://github.com/illegalstudio/elephc/releases/download/v{}", version())
}

/// Why a bundle could not be packed, fetched or used.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum BundleErrorKind {
    /// The bundle, its manifest or the index is malformed or does not match its checksum.
    Corrupt,
    /// The bundle is well formed but for another compiler build, version or target.
    Mismatch,
    /// The bundle is not cached and downloads are off.
    NotCached,
    /// The release has no bundle for the target.
    Unavailable,
    /// A download failed.
    Network,
    /// A local file operation failed.
    Io,
}

/// A bundle failure with the command that resolves it, when there is one.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BundleError {
    /// The broad reason.
    pub(crate) kind: BundleErrorKind,
    /// What went wrong.
    pub(crate) message: String,
    /// A command that resolves it.
    pub(crate) recovery: Option<String>,
}

impl BundleError {
    /// A failure of `kind`.
    pub(crate) fn new(kind: BundleErrorKind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), recovery: None }
    }

    /// A malformed or tampered bundle, manifest or index.
    pub(crate) fn corrupt(message: impl Into<String>) -> Self {
        Self::new(BundleErrorKind::Corrupt, message)
    }

    /// A bundle for another compiler build, version or target.
    pub(crate) fn mismatch(message: impl Into<String>) -> Self {
        Self::new(BundleErrorKind::Mismatch, message)
    }

    /// A local file operation on `path` that failed with `error`.
    pub(crate) fn io(action: &str, path: &std::path::Path, error: impl fmt::Display) -> Self {
        Self::new(BundleErrorKind::Io, format!("cannot {action} '{}': {error}", path.display()))
    }

    /// Attaches the command that resolves the failure.
    pub(crate) fn with_recovery(mut self, command: impl Into<String>) -> Self {
        self.recovery = Some(command.into());
        self
    }
}

impl fmt::Display for BundleError {
    /// Writes the message, then the recovery command on its own line.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)?;
        if let Some(recovery) = &self.recovery {
            write!(formatter, "\nrecovery: {recovery}")?;
        }
        Ok(())
    }
}

#[cfg(test)]
#[path = "tests.rs"]
mod end_to_end;

#[cfg(test)]
mod tests {
    use super::*;

    /// File names carry the version and the target, and the URL joins without a double slash.
    #[test]
    fn names_follow_the_release_convention() {
        let target = Target::parse("ios-sim-arm64").expect("target");
        let version = version();
        assert_eq!(bundle_file_name(target), format!("elephc-bridges-v{version}-ios-sim-arm64.tar.gz"));
        assert_eq!(index_file_name(), format!("elephc-bridges-v{version}.json"));
        assert_eq!(sums_file_name(), format!("elephc-bridges-v{version}-SHA256SUMS"));
        let settings = BundleSettings {
            cache_root: PathBuf::from("/cache"),
            base_url: "file:///mirror".to_string(),
            offline: false,
        };
        assert_eq!(settings.asset_url("x.json"), "file:///mirror/x.json");
        assert!(default_base_url().starts_with("https://github.com/illegalstudio/elephc/releases/download/v"));
    }
}
