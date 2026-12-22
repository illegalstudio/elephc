//! Purpose:
//! The values one pipeline run returns: what a successful compilation produced, or the
//! failure that stopped it, instead of printing and exiting the process.
//!
//! Called from:
//! - Every fallible stage of `crate::pipeline`, which returns `PipelineFailure`.
//! - `crate::pipeline::compile()` and its siblings, which render a failure the way the
//!   command line always has and exit with status 1.
//! - `crate::api::Compiler`, which turns both into the public types.
//!
//! Key details:
//! - `PipelineFailure::report_to_terminal` reproduces the exact stderr text each former
//!   exit site printed, so the command line's output does not change.

use std::path::PathBuf;
use std::time::Duration;

use crate::api::{FailureKind, Recovery};
use crate::errors::{self, CompileError};

/// Why a compilation stopped.
#[derive(Debug)]
pub(crate) enum PipelineFailure {
    /// A diagnostic tied to the PHP source, rendered with its location.
    Compile(CompileError),
    /// A diagnostic the command line prints verbatim on stderr.
    Message {
        /// The category reported to library callers.
        kind: FailureKind,
        /// The exact text the command line prints, possibly several lines.
        text: String,
        /// The text library callers receive when it differs from `text`, for example
        /// without the command line's usage hint.
        plain: Option<String>,
        /// The command that resolves the failure, for library callers; the command line
        /// prints it inside `text`.
        recovery: Option<Recovery>,
    },
}

impl PipelineFailure {
    /// Wraps a source diagnostic.
    pub(crate) fn compile(error: CompileError) -> Self {
        Self::Compile(error)
    }

    /// Wraps a verbatim message of the given category.
    pub(crate) fn message(kind: FailureKind, text: impl Into<String>) -> Self {
        Self::Message { kind, text: text.into(), plain: None, recovery: None }
    }

    /// Wraps a message whose command-line text carries terminal-only context (a usage hint),
    /// with the shorter `plain` text library callers receive instead.
    pub(crate) fn message_with_plain(
        kind: FailureKind,
        text: impl Into<String>,
        plain: impl Into<String>,
    ) -> Self {
        Self::Message { kind, text: text.into(), plain: Some(plain.into()), recovery: None }
    }

    /// Attaches the command that resolves a verbatim message, as data for library callers.
    pub(crate) fn with_recovery(mut self, command: Option<(String, Option<PathBuf>)>) -> Self {
        if let Self::Message { recovery, .. } = &mut self {
            *recovery = command.map(|(command, directory)| Recovery { command, directory });
        }
        self
    }

    /// The command that resolves this failure, when one is known.
    pub(crate) fn recovery(&self) -> Option<&Recovery> {
        match self {
            Self::Compile(_) => None,
            Self::Message { recovery, .. } => recovery.as_ref(),
        }
    }

    /// The category of this failure.
    pub(crate) fn kind(&self) -> FailureKind {
        match self {
            Self::Compile(_) => FailureKind::Source,
            Self::Message { kind, .. } => *kind,
        }
    }

    /// The text a library caller receives for a verbatim message.
    pub(crate) fn library_text(&self) -> Option<&str> {
        match self {
            Self::Compile(_) => None,
            Self::Message { text, plain, .. } => Some(plain.as_deref().unwrap_or(text)),
        }
    }

    /// Prints the failure on stderr exactly as the command line did before it returned values.
    pub(crate) fn report_to_terminal(&self) {
        crate::progress::clear();
        match self {
            Self::Compile(error) => errors::report(error),
            Self::Message { text, .. } => eprintln!("{text}"),
        }
    }
}

impl From<CompileError> for PipelineFailure {
    /// Treats every bare compiler diagnostic as a source failure.
    fn from(error: CompileError) -> Self {
        Self::Compile(error)
    }
}

/// Which final step a successful compilation stopped at.
#[derive(Debug)]
pub(crate) enum OutcomeMode {
    /// `--check`: the program type-checked; nothing was written.
    Checked,
    /// `--emit ir`: the textual EIR of the program.
    Ir(String),
    /// `--emit asm`: the user assembly was written; nothing was assembled or linked.
    Assembly,
    /// The requested artifact (executable, library or PHP module) was linked.
    Artifact,
}

/// The files a successful compilation left on disk.
#[derive(Debug, Default)]
pub(crate) struct ProducedFiles {
    /// The generated user assembly.
    pub(crate) assembly: Option<PathBuf>,
    /// The JSON source map of the assembly, when requested.
    pub(crate) source_map: Option<PathBuf>,
    /// The executable, static library, shared library or PHP module.
    pub(crate) artifact: Option<PathBuf>,
    /// The C header describing a library's exported functions.
    pub(crate) header: Option<PathBuf>,
    /// The object file, kept only when debug information depends on it.
    pub(crate) object: Option<PathBuf>,
    /// The `.key` sidecar of a probe-enabled build.
    pub(crate) build_key: Option<PathBuf>,
}

/// What one successful pipeline run produced.
#[derive(Debug)]
pub(crate) struct PipelineOutcome {
    /// The final step reached.
    pub(crate) mode: OutcomeMode,
    /// Files written to disk.
    pub(crate) files: ProducedFiles,
    /// Recorded phase durations, empty unless timings were requested.
    pub(crate) phases: Vec<(&'static str, Duration)>,
    /// Notes recorded beside the timings (for example the runtime cache status).
    pub(crate) notes: Vec<String>,
}

impl PipelineOutcome {
    /// Builds an outcome from the run's final step, its files and its timing collector.
    pub(crate) fn new(
        mode: OutcomeMode,
        files: ProducedFiles,
        timings: &crate::timings::CompileTimings,
    ) -> Self {
        Self {
            mode,
            files,
            phases: timings.phases().to_vec(),
            notes: timings.notes().to_vec(),
        }
    }
}

/// The result of one pipeline run.
pub(crate) type PipelineResult<T = PipelineOutcome> = Result<T, PipelineFailure>;
