//! Purpose:
//! Resolves include file paths and parses included PHP/LFC source files.
//! Runs lexer, parser, and magic-constant substitution for included files, decoding the
//! source of a `compress.zlib://` / `compress.bzip2://` include first.
//!
//! Called from:
//! - `crate::resolver::engine_includes` and include discovery.
//!
//! Key details:
//! - Included-file diagnostics are tagged with the target file and original include span.
//! - Each parse registers the path of its fresh source identity (`Span::register_source_path`),
//!   so a later diagnostic that carries only a span still names the included file.

use std::path::{Path, PathBuf};

use crate::errors::CompileError;
use crate::lexer;
use crate::parser;
use crate::parser::ast::Stmt;
use crate::span::Span;
use crate::source::SourceMode;

use super::include_urls::{read_include_source, IncludeCodec};

/// Resolves a relative include path against a base directory.
///
/// Returns the path unchanged if already absolute, otherwise joins it
/// with `base_dir`. The path string is not validated for existence.
pub(super) fn resolve_path(path: &str, base_dir: &Path) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        base_dir.join(p)
    }
}

/// Parses an included physical source file in the mode selected by its path.
///
/// Reads the file contents from disk, decodes them through `codec` (a `compress.zlib://` or
/// `compress.bzip2://` include), tokenizes, and parses to a `Vec<Stmt>`. The file's own path
/// names it in `__FILE__`, as PHP names the inner file of a compress URL. Errors include the
/// original `include_span` for diagnostics tracing.
pub(super) fn parse_file(
    path: &Path,
    codec: IncludeCodec,
    include_span: Span,
    defines: &std::collections::HashSet<String>,
) -> Result<Vec<Stmt>, CompileError> {
    let cannot_read = |e: &dyn std::fmt::Display| {
        CompileError::new(
            include_span,
            &format!("Cannot read '{}': {}", path.display(), e),
        )
    };
    // The include resolvers turn a stream that fails to open into PHP's warning (or a `require`
    // error) before parsing, so `None` only reaches here if the file changed in between.
    let bytes = read_include_source(path, codec)
        .map_err(|e| cannot_read(&e))?
        .ok_or_else(|| cannot_read(&"the compressed stream does not decode"))?;
    // The wording `read_to_string` used before decoding existed.
    let source = String::from_utf8(bytes)
        .map_err(|_| cannot_read(&"stream did not contain valid UTF-8"))?;

    let file = path.display().to_string();

    let mode = SourceMode::from_path(path);
    let source_id = Span::fresh_source_id();
    // Names this file in a later checker or lowering diagnostic, which carries only a span.
    Span::register_source_path(source_id, file.clone());
    let tokens = lexer::tokenize_with_mode_and_source_id(&source, mode, source_id)
        .map_err(|e| e.with_file(file.clone()))?;

    // Both resolver passes parse this file; naming its anonymous classes after the file keeps the
    // declaration discovery found and the body resolution inlines referring to one class. The
    // canonical path names them, as discovery merges includes by it: two spellings of one path
    // must agree too.
    let canonical = path.canonicalize().unwrap_or_else(|_| path.to_path_buf());
    let parsed = parser::with_anonymous_class_scope(&canonical.to_string_lossy(), || {
        parser::parse_with_mode(&tokens, mode)
    })
    .map_err(|e| e.with_file(file))?;
    crate::source::finalize_physical_program(parsed, &source, path, mode, defines)
}
