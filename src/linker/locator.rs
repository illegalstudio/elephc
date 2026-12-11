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
use crate::codegen::platform::Target;

/// Where bridge archives are looked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum BridgeLocator {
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
pub(crate) fn set_active(locator: BridgeLocator) {
    ACTIVE.with(|active| *active.borrow_mut() = locator);
    RESOLVED_BUNDLE.with(|resolved| *resolved.borrow_mut() = None);
    COMMAND_LINE_BUNDLE.with(|bundle| *bundle.borrow_mut() = None);
}

/// The installed bundle's `lib/` for the compilation's target, and whether discovery searches
/// it first (another target than the host), when the bundle cache has one.
pub(crate) fn command_line_bundle() -> Option<(PathBuf, bool)> {
    if let Some(found) = COMMAND_LINE_BUNDLE.with(|bundle| bundle.borrow().clone()) {
        return found;
    }
    let target = crate::codegen_support::compile_target();
    let found = crate::bundles::installed_lib_dir(target, &BundleSettings::from_environment())
        .map(|lib_dir| (lib_dir, target != Target::detect_host()));
    COMMAND_LINE_BUNDLE.with(|bundle| *bundle.borrow_mut() = Some(found.clone()));
    found
}

/// The `lib/` directory of the bundle the `Bundle` locator names, installing it on first use.
pub(crate) fn bundle_lib_dir(target: Target, settings: &BundleSettings) -> Result<PathBuf, BundleError> {
    if let Some(resolved) = RESOLVED_BUNDLE.with(|resolved| resolved.borrow().clone()) {
        return resolved;
    }
    let resolved = crate::bundles::ensure(target, settings);
    RESOLVED_BUNDLE.with(|slot| *slot.borrow_mut() = Some(resolved.clone()));
    resolved
}

/// Returns the locator of the compilation on this thread.
pub(crate) fn active() -> BridgeLocator {
    ACTIVE.with(|active| active.borrow().clone())
}

/// The directory of the source tree this compiler was built from.
pub(crate) fn compiler_source_tree() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

/// Whether the source tree this compiler was built from is present with its bridge crates,
/// which is the case for a checkout or a git dependency and not for a published package.
pub(crate) fn source_tree_has_bridges() -> bool {
    compiler_source_tree().join("crates").join("elephc-crypto").join("Cargo.toml").is_file()
}

/// The Cargo target directory a library compilation builds a missing or stale bridge in.
///
/// It is never the target directory of a Cargo build running the library: a `build.rs` that
/// compiles PHP runs while its own build holds the lock of that build's target directory, which
/// the environment (`CARGO_TARGET_DIR`) or a shared Cargo configuration can make this tree's
/// too, and a nested `cargo build` there would wait for that lock forever.
pub(crate) fn library_bridge_target_dir(tree: &Path) -> PathBuf {
    tree.join("target").join("elephc-library-bridges")
}

/// Where a library compilation looks for the bridge archives of `tree`: first the directory it
/// builds them in, then the tree's own Cargo output, debug before release, so archives a
/// `cargo build` of the checkout left are linked without building them again.
/// `CARGO_TARGET_DIR` and `CARGO_BUILD_TARGET` are honoured as a `cargo build` run in the tree
/// would: the nested build inherits `CARGO_BUILD_TARGET`, and its target directory is set.
pub(crate) fn source_tree_output_dirs(tree: &Path) -> Vec<PathBuf> {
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
fn source_tree_output_dirs_with(
    tree: &Path,
    target_dir: Option<&std::ffi::OsStr>,
    build_target: Option<&std::ffi::OsStr>,
) -> Vec<PathBuf> {
    [false, true]
        .into_iter()
        .map(|release| super::bridges::cargo_output_dir(tree, target_dir, build_target, release))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The locator is per thread: a value installed on one thread is not seen by another.
    #[test]
    fn locators_are_per_thread() {
        set_active(BridgeLocator::Unavailable);
        let other = std::thread::spawn(active).join().expect("thread finishes");
        assert_eq!(other, BridgeLocator::Discover);
        assert_eq!(active(), BridgeLocator::Unavailable);
        set_active(BridgeLocator::Discover);
    }

    /// A source tree's bridge archives are looked for where a library compilation builds them,
    /// then in the tree's debug and release output.
    #[test]
    fn source_tree_output_is_the_library_build_then_debug_then_release() {
        let tree = Path::new("/src/elephc");
        let dirs = source_tree_output_dirs(tree);
        assert_eq!(dirs.len(), 3);
        assert!(dirs[0].starts_with(library_bridge_target_dir(tree)) && dirs[0].ends_with("debug"));
        assert!(!dirs[1].starts_with(library_bridge_target_dir(tree)) && dirs[1].ends_with("debug"));
        assert!(dirs[2].ends_with("release"));
    }

    /// The lookup follows the directories the inherited `cargo build` writes: under the
    /// target directory it names, and under the build target's triple when one is set.
    #[test]
    fn source_tree_output_follows_the_cargo_environment() {
        use std::ffi::OsStr;
        let tree = Path::new("/src/elephc");
        assert_eq!(
            source_tree_output_dirs_with(tree, None, None),
            vec![tree.join("target/debug"), tree.join("target/release")]
        );
        assert_eq!(
            source_tree_output_dirs_with(tree, Some(OsStr::new("out")), Some(OsStr::new("x86_64-unknown-linux-gnu"))),
            vec![
                tree.join("out/x86_64-unknown-linux-gnu/debug"),
                tree.join("out/x86_64-unknown-linux-gnu/release"),
            ]
        );
    }
}
