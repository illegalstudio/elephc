//! Purpose:
//! Exposes curated native dependency commands, immutable catalog types, and read-only compilation resolution.
//!
//! Called from:
//! - Top-level CLI dispatch, compiler pipeline integration, tests, and future curated package recipes.
//!
//! Key details:
//! - Native commands own materialization; compilation resolution is read-only and never falls back to system libraries.

pub mod error;
pub mod project;
pub mod archive;
pub mod cache;
pub mod catalog;
pub mod cli;
pub mod doctor;
pub mod download;
pub mod lockfile;
pub mod manifest;
pub mod materialize;
pub mod orchestration;
pub mod prune;
pub mod receipt;
pub mod recipe;
pub mod recipes;
pub mod requirements;
pub mod resolver;
pub mod toolchain;
pub mod util;
pub use util::atomic_write;

use std::path::Path;

pub use catalog::{packages, version, ArchiveFormat, PackageSpec, PackageVersion, SourceArchive};
pub use cli::{native_help, parse_native_args, NativeCommand, NativeOptions, NativeParseOutcome};
pub use elephc_core::native_deps::error::{NativeError, NativeErrorKind};
pub use elephc_core::native_deps::error::recovery_from_project;
pub use orchestration::NativeRunOutput;
pub use elephc_core::native_deps::project::{discover_for_source, ProjectPaths};
pub use requirements::NativeRequirement;
pub use resolver::{resolve_for_compilation, resolve_for_compilation_in_cache, ResolvedNativePackage};
pub use toolchain::NativeToolchain;
/// Shared with `php_ext`, which compiles hosted extensions with the same target
/// toolchain. Re-exported rather than reimplemented so both paths keep the same
/// environment hygiene and exit-code checking.
pub use toolchain::run_checked;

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
