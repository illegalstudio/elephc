//! Purpose:
//! Exposes curated native dependency commands, immutable catalog types, and read-only compilation resolution.
//!
//! Called from:
//! - Top-level CLI dispatch, compiler pipeline integration, tests, and future curated package recipes.
//!
//! Key details:
//! - Native commands own materialization; compilation resolution is read-only and never falls back to system libraries.

pub(crate) mod archive;
pub(crate) mod cache;
mod catalog;
mod cli;
mod doctor;
mod download;
mod error;
mod lockfile;
mod manifest;
mod materialize;
mod orchestration;
mod prune;
pub(crate) mod project;
mod receipt;
mod recipe;
mod recipes;
mod requirements;
mod resolver;
pub(crate) mod toolchain;
mod util;
pub(crate) use util::atomic_write;

use std::collections::HashSet;
use std::path::Path;

pub use catalog::{packages, version, ArchiveFormat, PackageSpec, PackageVersion, SourceArchive};
pub use cli::{native_help, parse_native_args, NativeCommand, NativeOptions, NativeParseOutcome};
pub use error::{NativeError, NativeErrorKind};
pub use orchestration::NativeRunOutput;
pub use project::{discover_for_source, ProjectPaths};
pub use requirements::NativeRequirement;
pub use resolver::{resolve_for_compilation, resolve_for_compilation_in_cache, ResolvedNativePackage};
pub use toolchain::NativeToolchain;

/// Native packages a project manifest already declares, plus whether its lock still
/// matches that manifest. A scan uses this to avoid demanding a package forever.
#[derive(Debug, Default)]
pub(crate) struct DeclaredPackages {
    pub(crate) packages: HashSet<String>,
    pub(crate) lock_fresh: bool,
}

/// Reads the manifest/lock nearest `source`. Returns `None` when there is no project.
pub(crate) fn declared_packages(source: &Path) -> Option<DeclaredPackages> {
    let project = project::discover_for_source(source).ok().flatten()?;
    let manifest = manifest::ManifestDocument::load(&project.manifest).ok()?;
    let packages = manifest.dependencies().keys().cloned().collect();
    let lock_fresh = lockfile::NativeLock::load(&project.lock)
        .ok()
        .map(|lock| lock.validate_current(&manifest).is_ok())
        .unwrap_or(false);
    Some(DeclaredPackages { packages, lock_fresh })
}

/// Shared with `php_ext`, which compiles hosted extensions with the same target
/// toolchain. Re-exported rather than reimplemented so both paths keep the same
/// environment hygiene and exit-code checking.
pub(crate) use toolchain::run_checked;

/// Executes a native command with the production HTTPS, curated recipe, and system toolchain services.
pub fn run_native_command(command: &NativeCommand, cwd: &Path) -> Result<NativeRunOutput, NativeError> {
    let downloader = download::HttpsDownloader::new()?;
    orchestration::run_native_command_with(
        command,
        cwd,
        &downloader,
        &recipe::CuratedRecipes,
        &toolchain::SystemToolchains,
    )
}
