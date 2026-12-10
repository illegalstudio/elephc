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

/// Where bridge archives are looked for.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) enum BridgeLocator {
    /// The command line: the per-bridge environment override, the executable's directory and
    /// its sibling `lib/`, the build tree, and an automatic `cargo build` in a source checkout.
    #[default]
    Discover,
    /// Only the source tree this compiler was built from: its Cargo output directories, and an
    /// automatic `cargo build` there. Host-target archives only.
    SourceTree,
    /// Only these directories, in order; they hold the archives for the compilation's target.
    Directories(Vec<PathBuf>),
    /// No bridge archive is available; a program that needs one fails to link.
    Unavailable,
}

thread_local! {
    /// The locator of the compilation running on this thread.
    static ACTIVE: RefCell<BridgeLocator> = const { RefCell::new(BridgeLocator::Discover) };
}

/// Installs the locator the compilation on this thread uses.
pub(crate) fn set_active(locator: BridgeLocator) {
    ACTIVE.with(|active| *active.borrow_mut() = locator);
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

/// The Cargo output directories of `tree`, debug first: where a source build leaves its
/// bridge archives. `CARGO_TARGET_DIR` is honoured because the `cargo build` that fills them
/// inherits it.
pub(crate) fn source_tree_output_dirs(tree: &Path) -> Vec<PathBuf> {
    let root = match std::env::var_os("CARGO_TARGET_DIR").filter(|directory| !directory.is_empty()) {
        Some(directory) => tree.join(directory),
        None => tree.join("target"),
    };
    vec![root.join("debug"), root.join("release")]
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

    /// A source tree's bridge archives are looked for in its debug, then release output.
    #[test]
    fn source_tree_output_is_debug_then_release() {
        let dirs = source_tree_output_dirs(Path::new("/src/elephc"));
        assert_eq!(dirs.len(), 2);
        assert!(dirs[0].ends_with("debug") && dirs[1].ends_with("release"));
    }
}
