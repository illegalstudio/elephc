//! Purpose:
//! Runs one library compilation: builds the command line's configuration from the options,
//! applies the project manifest, drives the pipeline while collecting every message, and turns
//! the outcome or failure into the public result types.
//!
//! Called from:
//! - Rust programs through `elephc::Compiler`.
//!
//! Key details:
//! - Every compilation runs on a thread of its own. The compiler keeps its per-compilation
//!   state in thread-locals that one command-line run never had to reset; a fresh thread starts
//!   every compilation from a clean slate, keeps parallel compilations apart, and frees that
//!   state when it ends.
//! - On that thread the compilation runs inside `with_compiler_stack` (deep ASTs need the large
//!   stack the command line also uses) and `catch_unwind`, so a compiler bug becomes
//!   `FailureKind::Internal` instead of unwinding into the caller.
//! - Messages are collected by the thread-local diagnostic sink, so the compilation prints
//!   nothing.

use std::path::{Path, PathBuf};
use std::time::Duration;

use super::diagnostic::{CompileFailure, Diagnostic, FailureKind, Severity};
use super::options::{configuration_failure, CompileOptions};
use super::source::Source;
use crate::errors::sink;
use crate::pipeline::{OutcomeMode, PipelineFailure, PipelineOutcome};

/// Where a compilation stops.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Mode {
    /// Parse and type-check only; nothing is written (`--check`).
    Check,
    /// Lower to EIR and return its text; nothing is written (`--emit ir`).
    Ir,
    /// Generate the assembly file and stop (`--emit asm`).
    Assembly,
    /// Assemble and link the configured artifact.
    Build,
}

/// What a successful compilation produced.
#[derive(Clone, Debug, Default)]
#[non_exhaustive]
pub struct CompileOutput {
    /// The executable, library or PHP extension, for a build.
    pub artifact: Option<PathBuf>,
    /// The C header describing a static or shared library's exported functions.
    pub header: Option<PathBuf>,
    /// The generated assembly, for an assembly-only run or a build that keeps it.
    pub assembly: Option<PathBuf>,
    /// The JSON source map, when requested.
    pub source_map: Option<PathBuf>,
    /// The object file, kept when debug information is requested.
    pub object: Option<PathBuf>,
    /// The `.key` file of a build with transaction monitoring.
    pub build_key: Option<PathBuf>,
    /// The program's textual EIR, for [`Mode::Ir`].
    pub ir: Option<String>,
    /// Warnings, deprecations and notes raised by the compilation.
    pub diagnostics: Vec<Diagnostic>,
    /// The duration of each compiler phase, when timings were requested.
    pub timings: Vec<(String, Duration)>,
}

/// Compiles PHP programs with one set of options.
///
/// ```no_run
/// use elephc::{CompileOptions, Compiler, Source};
///
/// let compiler = Compiler::with_options(CompileOptions::new().output_dir("build"));
/// let output = compiler.build(&Source::code("<?php echo 'hello';"))?;
/// println!("built {}", output.artifact.expect("an executable").display());
/// for warning in &output.diagnostics {
///     eprintln!("{}", warning.rendered());
/// }
/// # Ok::<(), elephc::CompileFailure>(())
/// ```
#[derive(Clone, Debug, Default)]
pub struct Compiler {
    options: CompileOptions,
}

impl Compiler {
    /// A compiler with the default options: an executable for the host.
    pub fn new() -> Self {
        Self::default()
    }

    /// A compiler with the given options.
    pub fn with_options(options: CompileOptions) -> Self {
        Self { options }
    }

    /// The options every compilation of this compiler uses.
    pub fn options(&self) -> &CompileOptions {
        &self.options
    }

    /// Checks that the tools a build with these options needs (assembler, linker, archiver,
    /// Apple SDK, PHP SDK) are present, without compiling anything. A ready preflight does not
    /// guarantee the build: a present tool can still be the wrong one.
    pub fn preflight(&self) -> super::Preflight {
        super::preflight::check(
            self.options.configured_target(),
            self.options.configured_artifact(),
            self.options.configured_php_config(),
        )
    }

    /// Parses and type-checks `source` without writing anything.
    pub fn check(&self, source: &Source) -> Result<CompileOutput, CompileFailure> {
        self.compile(source, Mode::Check)
    }

    /// Returns the textual EIR of `source` in [`CompileOutput::ir`].
    pub fn emit_ir(&self, source: &Source) -> Result<CompileOutput, CompileFailure> {
        self.compile(source, Mode::Ir)
    }

    /// Writes the assembly of `source` for the configured artifact kind and stops.
    pub fn emit_assembly(&self, source: &Source) -> Result<CompileOutput, CompileFailure> {
        self.compile(source, Mode::Assembly)
    }

    /// Builds the configured artifact from `source`.
    pub fn build(&self, source: &Source) -> Result<CompileOutput, CompileFailure> {
        self.compile(source, Mode::Build)
    }

    /// Compiles `source` up to `mode`. Nothing is printed and the process never exits: every
    /// message is in the returned value.
    pub fn compile(&self, source: &Source, mode: Mode) -> Result<CompileOutput, CompileFailure> {
        let options = self.options.clone();
        let source = source.clone();
        let spawned = std::thread::Builder::new()
            .name("elephc-compile".to_string())
            .stack_size(COMPILE_THREAD_STACK_BYTES)
            .spawn(move || compile_on_current_thread(&options, &source, mode));
        let handle = match spawned {
            Ok(handle) => handle,
            Err(error) => {
                return Err(internal_failure(
                    format!("could not start the compiler thread: {error}"),
                    Vec::new(),
                ));
            }
        };
        match handle.join() {
            Ok(result) => result,
            // `compile_on_current_thread` catches the compiler's panics; reaching this arm means
            // the panic escaped while its own result was being assembled.
            Err(payload) => Err(internal_failure(panic_message(payload.as_ref()), Vec::new())),
        }
    }
}

/// The initial stack of a compilation thread. `with_compiler_stack` grows it on demand to the
/// size the command line runs with, so this only has to cover the code around it.
const COMPILE_THREAD_STACK_BYTES: usize = 8 * 1024 * 1024;

/// Runs one compilation on the calling thread, which must be a fresh one: collects every
/// message and turns a panic into an internal failure.
fn compile_on_current_thread(
    options: &CompileOptions,
    source: &Source,
    mode: Mode,
) -> Result<CompileOutput, CompileFailure> {
    let guard = sink::begin_collecting();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        crate::compiler_stack::with_compiler_stack(|| run(options, source, mode))
    }));
    let collected: Vec<Diagnostic> = guard.take().iter().map(Diagnostic::from_collected).collect();
    match caught {
        Ok(Ok(outcome)) => Ok(into_output(outcome, collected)),
        Ok(Err(mut failure)) => {
            failure.diagnostics.extend(collected);
            Err(failure)
        }
        Err(payload) => Err(internal_failure(panic_message(payload.as_ref()), collected)),
    }
}

/// An internal failure for a compiler bug described by `detail`, followed by the messages
/// raised before it.
fn internal_failure(detail: String, collected: Vec<Diagnostic>) -> CompileFailure {
    let mut diagnostics = vec![Diagnostic::from_text(
        Severity::Error,
        &format!("error: internal compiler error: {detail}; please report it"),
    )];
    diagnostics.extend(collected);
    CompileFailure::new(FailureKind::Internal, diagnostics)
}

/// Configures and runs the pipeline for one source, with the collector already installed.
fn run(options: &CompileOptions, source: &Source, mode: Mode) -> Result<PipelineOutcome, CompileFailure> {
    let filename = source.path().to_string_lossy().into_owned();
    let mut config = options.to_cli_config(filename, mode)?;
    if options.uses_project_manifest() {
        crate::entry::try_apply_project_ini(&mut config).map_err(configuration_failure)?;
        crate::entry::try_apply_project_monitoring(&mut config).map_err(configuration_failure)?;
    }
    crate::entry::emit_ini_override_warnings(&config);
    let output_dir = options.output_directory();
    if let Some(dir) = output_dir.filter(|_| matches!(mode, Mode::Assembly | Mode::Build)) {
        std::fs::create_dir_all(dir).map_err(|error| {
            CompileFailure::new(
                FailureKind::Io,
                vec![Diagnostic::from_text(
                    Severity::Error,
                    &format!("error: cannot create the output directory '{}': {error}", dir.display()),
                )],
            )
        })?;
    }
    let output = output_dir.map(|dir| entry_output(dir, source.path()));
    crate::pipeline::run_for_library(config, source.code_text(), output.as_deref()).map_err(|failure| {
        let mut failure = failure_from_pipeline(failure);
        if failure.kind == FailureKind::MissingBridge {
            failure.diagnostics.push(Diagnostic::from_text(
                Severity::Note,
                "note: give the archives built for the compilation's target with \
                 CompileOptions::bridges(Bridges::directory(..))",
            ));
        }
        failure
    })
}

/// The output base the pipeline derives every output name from: the source's file name inside
/// the output directory.
fn entry_output(dir: &Path, source: &Path) -> String {
    let name = source.file_name().map(Path::new).unwrap_or(Path::new("main.php"));
    dir.join(name).to_string_lossy().into_owned()
}

/// Converts a pipeline failure into the public failure, error first.
fn failure_from_pipeline(failure: PipelineFailure) -> CompileFailure {
    let diagnostic = match &failure {
        PipelineFailure::Compile(error) => Diagnostic::from_error(error),
        PipelineFailure::Message { .. } => Diagnostic::from_text(
            Severity::Error,
            failure.library_text().unwrap_or_default(),
        ),
    };
    let mut public = CompileFailure::new(failure.kind(), vec![diagnostic]);
    public.recovery = failure.recovery().cloned();
    public
}

/// Converts a pipeline outcome and the collected messages into the public output.
fn into_output(outcome: PipelineOutcome, diagnostics: Vec<Diagnostic>) -> CompileOutput {
    let PipelineOutcome { mode, files, phases, notes } = outcome;
    let mut diagnostics = diagnostics;
    diagnostics.extend(notes.iter().map(|note| Diagnostic::from_text(Severity::Note, note)));
    CompileOutput {
        artifact: files.artifact,
        header: files.header,
        assembly: files.assembly,
        source_map: files.source_map,
        object: files.object,
        build_key: files.build_key,
        ir: match mode {
            OutcomeMode::Ir(text) => Some(text),
            OutcomeMode::Checked | OutcomeMode::Assembly | OutcomeMode::Artifact => None,
        },
        diagnostics,
        timings: phases.into_iter().map(|(name, duration)| (name.to_string(), duration)).collect(),
    }
}

/// The text of a caught panic payload.
fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&str>() {
        (*text).to_string()
    } else if let Some(text) = payload.downcast_ref::<String>() {
        text.clone()
    } else {
        "a panic without a message".to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Outputs are named after the source's file name inside the output directory.
    #[test]
    fn output_directory_keeps_the_source_name() {
        assert_eq!(
            entry_output(Path::new("/out"), Path::new("/src/app/index.php")),
            "/out/index.php"
        );
        assert_eq!(entry_output(Path::new("build"), Path::new("main.php")), "build/main.php");
    }

    /// A panic payload's text is recovered for both literal and formatted panics.
    #[test]
    fn panic_payloads_keep_their_message() {
        assert_eq!(panic_message(&"boom"), "boom");
        assert_eq!(panic_message(&String::from("formatted")), "formatted");
        assert_eq!(panic_message(&42_u8), "a panic without a message");
    }
}
