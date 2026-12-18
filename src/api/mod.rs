//! Purpose:
//! The stable library interface: compile PHP from a file or a string into every artifact the
//! command line produces (executable, static or shared library, PHP extension), or stop at
//! checking, EIR or assembly, and get the result back as values instead of process output.
//!
//! Called from:
//! - Rust programs that depend on the `elephc` crate, through the re-exports at the crate root.
//!
//! Key details:
//! - Only the items re-exported here are covered by semantic versioning; the other public
//!   modules of the crate are compiler internals.
//! - A compilation never prints and never exits the process: warnings and notes are returned in
//!   [`CompileOutput::diagnostics`], failures in [`CompileFailure`], and an internal panic is
//!   caught and reported as [`FailureKind::Internal`].
//! - Options map onto the same configuration the command line builds, and share its option
//!   checks, so a library build and `elephc build` with the same settings produce the same files.

mod bridges;
mod compile;
mod diagnostic;
mod options;
mod preflight;
mod source;

pub use bridges::BridgeBundle;
pub use compile::{CompileOutput, Compiler, Mode};
pub use diagnostic::{CompileFailure, Diagnostic, FailureKind, Recovery, Severity};
pub use options::{ArtifactKind, Bridges, CompileOptions, Instrument, Target, WebIsolation};
pub use preflight::{Preflight, ToolCheck};
pub use source::Source;
