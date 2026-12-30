//! Purpose:
//! Chooses where the current compilation looks for bridge archives: the command line's
//! discovery, only the compiler's own source tree, an explicit list of directories, or nowhere.
//!
//! Called from:
//! - `crate::pipeline`, which installs the compilation's locator before any link work.
//! - `crate::linker::bridges`, which consults it before every archive lookup.
//!
//! Key details:
//! - The locator is thread-local, like the rest of the per-compilation settings. A command-line
//!   run keeps the default (`Discover`); a library compilation runs on its own thread and
//!   installs what its options ask for, so neither sees the other's choice.
//! - Only `Discover` reads the `ELEPHC_<NAME>_LIB_DIR` overrides, the executable's location and
//!   the working directory. A library compilation never does: what it links must not depend on
//!   where the embedding program runs from.

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use crate::bundles::{BundleError, BundleSettings};
use elephc_core::platform::Target;

/// Where bridge archives are looked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum BridgeLocator {
    /// The command line: the per-bridge environment override, the executable's directory and
    /// its sibling `lib/`, the build tree, and an automatic `cargo build` in a source checkout.
    /// When the bridge bundle of the compilation's target is installed in the bundle cache,
    /// its `lib/` is one more directory: searched first for another target (the directories
    /// next to the binary hold host archives), after them for the host (decision D8).
    #[default]
    Discover,
    /// Only the source tree this compiler was built from: its Cargo output directories, and an
    /// automatic `cargo build` there. Host-target archives only.
    SourceTree,
    /// Only these directories, in order; they hold the archives for the compilation's target.
    Directories(Vec<PathBuf>),
    /// The release bridge bundle of `target`, from the cache or downloaded as `settings` allow,
    /// resolved the first time the compilation needs a bridge.
    Bundle {
        /// The compilation's target.
        target: Target,
        /// Cache, mirror and download policy.
        settings: BundleSettings,
    },
    /// No bridge archive is available; a program that needs one fails to link.
    Unavailable,
}

thread_local! {
    /// The locator of the compilation running on this thread.
    static ACTIVE: RefCell<BridgeLocator> = const { RefCell::new(BridgeLocator::Discover) };
    /// The outcome of resolving the `Bundle` locator, kept for the rest of the compilation so
    /// every bridge it links asks the cache (or the network) once.
    static RESOLVED_BUNDLE: RefCell<Option<Result<PathBuf, BundleError>>> = const { RefCell::new(None) };
    /// The installed bundle the command line found for the compilation's target, looked up the
    /// first time discovery runs.
    static COMMAND_LINE_BUNDLE: RefCell<Option<Option<(PathBuf, bool)>>> = const { RefCell::new(None) };
}

/// Installs the locator the compilation on this thread uses.
pub fn set_active(locator: BridgeLocator) {
    ACTIVE.with(|active| *active.borrow_mut() = locator);
    RESOLVED_BUNDLE.with(|resolved| *resolved.borrow_mut() = None);
    COMMAND_LINE_BUNDLE.with(|bundle| *bundle.borrow_mut() = None);
}

/// The installed bundle's `lib/` for the compilation's target, and whether discovery searches
/// it first (another target than the host), when the bundle cache has one.
pub fn command_line_bundle() -> Option<(PathBuf, bool)> {
    if let Some(found) = COMMAND_LINE_BUNDLE.with(|bundle| bundle.borrow().clone()) {
        return found;
    }
    let target = elephc_core::compile_context::compile_target();
    let found = crate::bundles::installed_lib_dir(target, &BundleSettings::from_environment())
        .map(|lib_dir| (lib_dir, target != Target::detect_host()));
    COMMAND_LINE_BUNDLE.with(|bundle| *bundle.borrow_mut() = Some(found.clone()));
    found
}

/// The `lib/` directory of the bundle the `Bundle` locator names, installing it on first use.
pub fn bundle_lib_dir(target: Target, settings: &BundleSettings) -> Result<PathBuf, BundleError> {
    if let Some(resolved) = RESOLVED_BUNDLE.with(|resolved| resolved.borrow().clone()) {
        return resolved;
    }
    let resolved = crate::bundles::ensure(target, settings);
    RESOLVED_BUNDLE.with(|slot| *slot.borrow_mut() = Some(resolved.clone()));
    resolved
}

/// Returns the locator of the compilation on this thread.
pub fn active() -> BridgeLocator {
    ACTIVE.with(|active| active.borrow().clone())
}

/// The directory of the source tree this compiler was built from.
///
/// This crate lives at `crates/elephc-codegen-support`, so the workspace root
/// is two levels above its manifest dir.
pub fn compiler_source_tree() -> PathBuf {
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    manifest
        .ancestors()
        .find(|dir| dir.join("Cargo.toml").is_file() && dir.join("crates").is_dir())
        .map(PathBuf::from)
        .unwrap_or(manifest)
}

/// Whether the source tree this compiler was built from is present with its bridge crates,
/// which is the case for a checkout or a git dependency and not for a published package.
pub fn source_tree_has_bridges() -> bool {
    compiler_source_tree().join("crates").join("elephc-crypto").join("Cargo.toml").is_file()
}

/// The Cargo target directory a library compilation builds a missing or stale bridge in.
///
/// It is never the target directory of a Cargo build running the library: a `build.rs` that
/// compiles PHP runs while its own build holds the lock of that build's target directory, which
/// the environment (`CARGO_TARGET_DIR`) or a shared Cargo configuration can make this tree's
/// too, and a nested `cargo build` there would wait for that lock forever.
pub fn library_bridge_target_dir(tree: &Path) -> PathBuf {
    tree.join("target").join("elephc-library-bridges")
}

/// Where a library compilation looks for the bridge archives of `tree`: first the directory it
/// builds them in, then the tree's own Cargo output, debug before release, so archives a
/// `cargo build` of the checkout left are linked without building them again.
/// `CARGO_TARGET_DIR` and `CARGO_BUILD_TARGET` are honoured as a `cargo build` run in the tree
/// would: the nested build inherits `CARGO_BUILD_TARGET`, and its target directory is set.
pub fn source_tree_output_dirs(tree: &Path) -> Vec<PathBuf> {
    let build_target = std::env::var_os("CARGO_BUILD_TARGET");
    let library = library_bridge_target_dir(tree);
    let mut directories = vec![super::bridges::cargo_output_dir(
        tree,
        Some(library.as_os_str()),
        build_target.as_deref(),
        false,
    )];
    directories.extend(source_tree_output_dirs_with(
        tree,
        std::env::var_os("CARGO_TARGET_DIR").as_deref(),
        build_target.as_deref(),
    ));
    directories
}

/// [`source_tree_output_dirs`] for an explicit target directory and build target.
pub fn source_tree_output_dirs_with(
    tree: &Path,
    target_dir: Option<&std::ffi::OsStr>,
    build_target: Option<&std::ffi::OsStr>,
) -> Vec<PathBuf> {
    [false, true]
        .into_iter()
        .map(|release| super::bridges::cargo_output_dir(tree, target_dir, build_target, release))
        .collect()
}


