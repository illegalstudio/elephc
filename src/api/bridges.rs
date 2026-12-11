//! Purpose:
//! `Compiler::fetch_bridges`: installs the release bridge bundle of the configured target ahead
//! of a build, and reports where its archives are.
//!
//! Called from:
//! - Rust programs that depend on the `elephc` crate, typically a `build.rs` that links the
//!   bridge archives a static library needs into its host program.
//!
//! Key details:
//! - Uses the same settings a build with `Bridges::Release` (or `Bridges::Offline`) uses, so a
//!   later build finds the bundle without another lookup.

use std::path::PathBuf;

use super::compile::Compiler;
use super::diagnostic::{CompileFailure, Diagnostic, FailureKind, Recovery, Severity};
use super::options::{Bridges, Target};

/// An installed bridge bundle.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct BridgeBundle {
    /// The target the archives are built for.
    pub target: Target,
    /// The directory holding the archives.
    pub directory: PathBuf,
    /// Every archive the bundle carries, `directory/lib<name>.a`.
    pub archives: Vec<PathBuf>,
}

impl Compiler {
    /// Makes sure the release bridge bundle of the configured target is in the bundle cache,
    /// downloading and verifying it when it is not (unless the options choose
    /// [`Bridges::Offline`]), and returns where it is.
    ///
    /// A `build.rs` that compiles PHP into a static library links the bridges it needs from here:
    ///
    /// ```no_run
    /// use elephc::{ArtifactKind, CompileOptions, Compiler};
    ///
    /// let compiler = Compiler::with_options(CompileOptions::new().artifact(ArtifactKind::StaticLibrary));
    /// let bundle = compiler.fetch_bridges()?;
    /// println!("cargo:rustc-link-search=native={}", bundle.directory.display());
    /// # Ok::<(), elephc::CompileFailure>(())
    /// ```
    pub fn fetch_bridges(&self) -> Result<BridgeBundle, CompileFailure> {
        let target = self.options().configured_target();
        let mut settings = self.options().bundle_settings();
        if self.options().configured_bridges() == &Bridges::Offline {
            settings.offline = true;
        }
        let directory = crate::bundles::ensure(target.internal(), &settings).map_err(|error| {
            let mut failure = CompileFailure::new(
                FailureKind::MissingBridge,
                vec![Diagnostic::from_text(Severity::Error, &format!("error: {}", error.message))],
            );
            failure.recovery = error.recovery.map(|command| Recovery { command, directory: None });
            failure
        })?;
        let archives = crate::linker::bundle_archives(target.internal())
            .into_iter()
            .map(|archive| directory.join(archive.file_name))
            .collect();
        Ok(BridgeBundle { target, directory, archives })
    }
}
