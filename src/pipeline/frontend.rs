//! Purpose:
//! Reads, tokenizes, parses, and finalizes the physical source program.
//!
//! Called from:
//! - `crate::pipeline::compile()` before include and autoload resolution.
//!
//! Key details:
//! - Source mode and compiler defines remain fixed across tokenization, parsing, and finalization.

use std::collections::HashSet;

use super::*;

/// Produces the finalized physical AST, or the first fatal diagnostic.
///
/// `generated_source` replaces the file's contents when it is set. `compiler_generated` marks
/// that text as the compiler's own (the REPL host, a test-suite entry): its `extern` blocks
/// take the internal source profile, which text supplied by a library caller never does.
pub(super) fn read_and_parse(
    filename: &str,
    source_mode: SourceMode,
    defines: &HashSet<String>,
    timings: &mut CompileTimings,
    generated_source: Option<&str>,
    compiler_generated: bool,
    semantic_profile: crate::semantics::SemanticProfile,
) -> PipelineResult<parser::ast::Program> {
    crate::progress::phase("read");
    let phase_started = Instant::now();
    let source = match generated_source.map(str::to_owned).map(Ok)
        .unwrap_or_else(|| fs::read_to_string(filename)) {
        Ok(s) => s,
        Err(e) => {
            return Err(PipelineFailure::message(
                FailureKind::Io,
                format!("Error reading '{}': {}", filename, e),
            ));
        }
    };
    timings.record_since("read", phase_started);

    crate::progress::phase("tokenize");
    let phase_started = Instant::now();
    let tokens = match lexer::tokenize_with_semantics(&source, source_mode, 0, semantic_profile) {
        Ok(tokens) => tokens,
        Err(e) => return Err(PipelineFailure::compile(e.with_file(filename.to_string()))),
    };
    timings.record_since("tokenize", phase_started);

    crate::progress::phase("parse");
    let phase_started = Instant::now();
    let mut parsed = match parser::parse_with_mode(&tokens, source_mode) {
        Ok(ast) => ast,
        Err(e) => return Err(PipelineFailure::compile(e.with_file(filename.to_string()))),
    };
    if compiler_generated {
        for statement in &mut parsed {
            if matches!(statement.kind, parser::ast::StmtKind::ExternFunctionDecl { .. }) {
                statement.source_mode = SourceMode::Internal;
            }
        }
    }
    timings.record_since("parse", phase_started);

    crate::progress::phase("magic-constants");
    let phase_started = Instant::now();
    let main_file_path = Path::new(filename).to_path_buf();
    let parsed = match crate::source::finalize_physical_program_with_semantics(
        parsed,
        &source,
        &main_file_path,
        // The embedded host owns extern declarations, but its parsed PHP statements keep
        // their PHP source profile so eval still receives the user's --php-only setting.
        if compiler_generated { SourceMode::Internal } else { source_mode },
        &defines,
        semantic_profile,
    ) {
        Ok(parsed) => parsed,
        Err(e) => return Err(PipelineFailure::compile(e)),
    };
    timings.record_since("magic-constants", phase_started);
    Ok(parsed)
}
