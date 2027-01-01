//! Purpose:
//! Public diagnostic and failure values the library API returns instead of printing them.
//!
//! Called from:
//! - `crate::api::Compiler` when it converts a pipeline outcome or failure.
//! - `crate::pipeline::outcome::PipelineFailure`, which tags verbatim messages with a
//!   [`FailureKind`].
//!
//! Key details:
//! - `Diagnostic::rendered` is the plain text the command line prints on a non-interactive
//!   stderr, so tools can show the same message without reimplementing the format.

use std::fmt;
use std::path::PathBuf;

use crate::errors::sink::{Collected, LineSeverity};
use crate::errors::{CompileError, CompileWarning, WarningKind};

/// How serious a diagnostic is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Severity {
    /// The compilation failed because of it.
    Error,
    /// The compilation succeeded, but the code or configuration deserves a look.
    Warning,
    /// The code uses something PHP deprecates.
    Deprecation,
    /// Information about a decision the compiler took.
    Note,
}

/// One message from the compiler, with its location when it has one.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Diagnostic {
    /// How serious the message is.
    pub severity: Severity,
    /// The message text, without location or severity prefix.
    pub message: String,
    /// The PHP file the message points at, when known.
    pub file: Option<PathBuf>,
    /// The 1-based line, when the message has a position.
    pub line: Option<u32>,
    /// The 1-based column, when the message has a position.
    pub column: Option<u32>,
    /// Further errors reported together with this one.
    pub related: Vec<Diagnostic>,
    /// The plain one-line text the command line prints for this message.
    rendered: String,
}

impl Diagnostic {
    /// Returns the plain text the command line prints for this message, location included.
    pub fn rendered(&self) -> &str {
        &self.rendered
    }

    /// Converts a compiler error and its related errors.
    pub(crate) fn from_error(error: &CompileError) -> Self {
        let plain = crate::errors::plain_error(error);
        Self {
            severity: Severity::Error,
            message: error.message.clone(),
            file: plain.file.map(PathBuf::from),
            line: plain.line,
            column: plain.column,
            related: error.related.iter().map(Self::from_error).collect(),
            rendered: plain.text,
        }
    }

    /// Converts a compiler warning or deprecation.
    pub(crate) fn from_warning(warning: &CompileWarning) -> Self {
        let plain = crate::errors::plain_warning(warning);
        Self {
            severity: match warning.kind {
                WarningKind::Warning => Severity::Warning,
                WarningKind::Deprecation => Severity::Deprecation,
            },
            message: warning.message.clone(),
            file: plain.file.map(PathBuf::from),
            line: plain.line,
            column: plain.column,
            related: Vec::new(),
            rendered: plain.text,
        }
    }

    /// Builds a message without a source location from text the command line prints verbatim.
    pub(crate) fn from_text(severity: Severity, text: &str) -> Self {
        let message = strip_severity_prefix(text).to_string();
        Self {
            severity,
            message,
            file: None,
            line: None,
            column: None,
            related: Vec::new(),
            rendered: text.to_string(),
        }
    }

    /// Converts one message collected while the compilation ran.
    pub(crate) fn from_collected(collected: &Collected) -> Self {
        match collected {
            Collected::Warning(warning) => Self::from_warning(warning),
            Collected::Line { severity, text } => Self::from_text(
                match severity {
                    LineSeverity::Warning => Severity::Warning,
                    LineSeverity::Note => Severity::Note,
                },
                text,
            ),
        }
    }
}

impl fmt::Display for Diagnostic {
    /// Writes the plain text the command line prints for this message.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.rendered)
    }
}

/// Removes a leading `error:`, `warning:` or `note:` label (any case, with indentation)
/// from a verbatim line, so [`Diagnostic::message`] holds only the message.
fn strip_severity_prefix(text: &str) -> &str {
    let trimmed = text.trim_start();
    for label in ["error:", "warning:", "note:"] {
        // `get` rather than slicing: a byte offset inside a multi-byte character is not a match.
        if trimmed.get(..label.len()).is_some_and(|head| head.eq_ignore_ascii_case(label)) {
            return trimmed[label.len()..].trim_start();
        }
    }
    text
}

/// The broad reason a compilation failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum FailureKind {
    /// The PHP source is invalid: syntax, types, unsupported constructs.
    Source,
    /// The options, the project manifest or the target cannot work together.
    Configuration,
    /// A file could not be read or written.
    Io,
    /// The assembler, linker, SDK or another external tool failed or is missing.
    Toolchain,
    /// A bridge library the program needs could not be found.
    MissingBridge,
    /// A managed native package (such as `curl` or `pcre2`) is missing or unusable.
    NativeDependency,
    /// The backend could not generate code for the program.
    Backend,
    /// The compiler hit an internal error (a bug); please report it.
    Internal,
}

/// A command that resolves a failure, such as `elephc native add pcre2` for a managed native
/// package the program needs and the project does not declare.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub struct Recovery {
    /// The command line, starting with `elephc`.
    pub command: String,
    /// The directory to run it in: the project's root, or where the project search started.
    pub directory: Option<PathBuf>,
}

impl fmt::Display for Recovery {
    /// Writes the command as the command line suggests it, prefixed with the `cd` it needs.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.directory {
            Some(directory) => formatter.write_str(&crate::native_deps::recovery_from_project(directory, &self.command)),
            None => formatter.write_str(&self.command),
        }
    }
}

/// Why [`crate::api::Compiler::compile`] failed.
///
/// ```no_run
/// use elephc::{Compiler, FailureKind, Source};
///
/// match Compiler::new().check(&Source::file("broken.php")) {
///     Ok(_) => println!("ok"),
///     Err(failure) if failure.kind == FailureKind::Source => {
///         for diagnostic in &failure.diagnostics {
///             eprintln!("{}", diagnostic.rendered());
///         }
///     }
///     Err(failure) => {
///         eprintln!("{failure}");
///         if let Some(recovery) = &failure.recovery {
///             eprintln!("run: {recovery}");
///         }
///     }
/// }
/// ```
#[derive(Clone, Debug)]
#[non_exhaustive]
pub struct CompileFailure {
    /// The broad reason.
    pub kind: FailureKind,
    /// The error, followed by any warnings and notes raised before it.
    pub diagnostics: Vec<Diagnostic>,
    /// The command that resolves the failure, when the compiler knows one.
    pub recovery: Option<Recovery>,
}

impl CompileFailure {
    /// A failure of `kind` with its diagnostics and no known recovery.
    pub(crate) fn new(kind: FailureKind, diagnostics: Vec<Diagnostic>) -> Self {
        Self { kind, diagnostics, recovery: None }
    }

    /// Returns the first error diagnostic, which is the reason the compilation stopped.
    pub fn error(&self) -> Option<&Diagnostic> {
        self.diagnostics.iter().find(|diagnostic| diagnostic.severity == Severity::Error)
    }
}

impl fmt::Display for CompileFailure {
    /// Writes the error the compilation stopped on, as the command line prints it.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.error() {
            Some(error) => write!(formatter, "{error}"),
            None => write!(formatter, "compilation failed ({:?})", self.kind),
        }
    }
}

impl std::error::Error for CompileFailure {}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::span::Span;

    /// A verbatim `error:` line keeps its rendering and loses the label in `message`.
    #[test]
    fn verbatim_lines_drop_their_label_from_the_message() {
        let diagnostic = Diagnostic::from_text(Severity::Error, "error: cannot write 'a.s'");
        assert_eq!(diagnostic.message, "cannot write 'a.s'");
        assert_eq!(diagnostic.rendered(), "error: cannot write 'a.s'");
        let note = Diagnostic::from_text(Severity::Note, "  note: profile pinned");
        assert_eq!(note.message, "profile pinned");
    }

    /// A line that starts with multi-byte characters keeps its text instead of panicking
    /// where a label's length falls inside a character.
    #[test]
    fn lines_starting_with_multibyte_text_keep_their_message() {
        for text in ["ééé", "/srv/über/a.o: undefined symbol", "日本語のエラー"] {
            let diagnostic = Diagnostic::from_text(Severity::Error, text);
            assert_eq!(diagnostic.message, text);
        }
        let labelled = Diagnostic::from_text(Severity::Warning, "WARNING: über");
        assert_eq!(labelled.message, "über");
    }

    /// A positioned error keeps its location and the command line's plain rendering.
    #[test]
    fn positioned_errors_keep_their_location() {
        let error = CompileError::new(Span::new(3, 7), "Undefined variable: $x")
            .with_file("app.php".to_string());
        let diagnostic = Diagnostic::from_error(&error);
        assert_eq!(diagnostic.severity, Severity::Error);
        assert_eq!(diagnostic.line, Some(3));
        assert_eq!(diagnostic.column, Some(7));
        assert_eq!(diagnostic.file.as_deref(), Some(std::path::Path::new("app.php")));
        assert_eq!(diagnostic.rendered(), "error[app.php:3:7]: Undefined variable: $x");
    }
}
