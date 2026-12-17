//! Purpose:
//! Parses runtime PHP eval fragments into EvalIR statement form.
//! The module entry point validates fragment boundaries, delegates tokenization,
//! and hands tokens to focused parser state.
//!
//! Called from:
//! - `crate::ffi::execute::__elephc_eval_execute()`
//! - `crate::interpreter` tests and nested eval execution paths.
//!
//! Key details:
//! - PHP eval fragments are statement fragments and must not include opening
//!   `<?` / `<?php` tags.
//! - File and directory metadata are supplied by the eval context at execution time.
//! - Parsing runs on a dedicated temporary stack before any PHP execution can suspend.

pub(crate) mod generics;
mod docblocks;
mod names;
mod default_validation;
pub(crate) mod jumps;
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) mod repl;
pub(crate) mod state;

#[cfg(test)]
mod tests;

use crate::errors::EvalParseError;
use crate::eval_ir::EvalProgram;
use crate::lexer::{TokenKind, tokenize};
use elephc_chopper::syntax::errors::{CompileError, CompileErrorKind};
use state::FragmentInput;

pub(crate) use names::is_reserved_class_like_name as is_reserved_word;
pub(crate) use names::is_reserved_keyword;
pub(crate) use state::{EVAL_YIELD_FROM_INTRINSIC, EVAL_YIELD_INTRINSIC};
pub(crate) use default_validation::method_parameter_default_is_supported;

/// Parser frames must fit independently of the caller's native Fiber or host-thread stack.
const PARSER_STACK_BYTES: usize = 16 * 1024 * 1024;

/// Identifies where the shared frontend refused a runtime fragment.
#[derive(Debug)]
pub(crate) enum SharedParseFailure {
    Tokens,
    Syntax(CompileError),
    Lowering,
    InvalidJump(EvalParseError),
}

impl SharedParseFailure {
    /// Detects incomplete statement terminators without inferring them from message text.
    #[cfg(test)]
    fn missing_final_semicolon(&self, tokens: &[TokenKind]) -> bool {
        matches!(self, Self::Syntax(error) if error.kind == CompileErrorKind::ExpectedSemicolon)
            && self.at_eof(tokens)
    }

    /// Uses the preserved token ordinal to distinguish incomplete input from an earlier error.
    fn at_eof(&self, tokens: &[TokenKind]) -> bool {
        matches!(self, Self::Syntax(error) if usize::try_from(error.span.col).ok() == Some(tokens.len())
            && matches!(tokens.last(), Some(TokenKind::Eof)))
    }

    /// Projects the shared grammar diagnostic to the runtime status contract.
    fn eval_error(&self, tokens: &[TokenKind]) -> EvalParseError {
        match self {
            Self::Syntax(error) => match error.kind {
                CompileErrorKind::ExpectedSemicolon => EvalParseError::ExpectedSemicolon,
                CompileErrorKind::ExpectedVariable => EvalParseError::ExpectedVariable,
                CompileErrorKind::UnsupportedRuntimeConstruct => EvalParseError::UnsupportedConstruct,
                _ if self.at_eof(tokens) => EvalParseError::UnexpectedEof,
                _ => EvalParseError::UnexpectedToken,
            },
            Self::Tokens | Self::Lowering => EvalParseError::UnsupportedConstruct,
            Self::InvalidJump(error) => error.clone(),
        }
    }
}

/// Parses an eval fragment into by-name EvalIR statements.
///
/// A fragment used to be refused outright when it contained `<?` ANYWHERE, a string
/// included: `eval('echo "<?xml";')` failed where reference PHP 8.5.10 prints `<?xml`. The
/// lexer now owns the tags: after a `?>` it reads inline HTML up to the next `<?php`, and a
/// `<?php` met in code lexes as `<` then `?`, which the grammar refuses as PHP does
/// (`eval('<?php echo 1;')` is a parse error there too).
pub fn parse_fragment(code: &[u8]) -> Result<EvalProgram, EvalParseError> {
    if crate::lexer::contains_php_open_tag(code) {
        return Err(EvalParseError::PhpOpenTag);
    }
    with_parser_stack(|| {
        let source = crate::lexer::normalize_binary_source(code);
        parse_runtime_tokens(tokenize(&source)?, code.len(), false).map_err(|diagnostic| diagnostic.error())
    })
}

/// Builds EvalIR and the caller-scope metadata for a fragment parsed by Chopper.
fn lower_shared_program(parser: &FragmentInput) -> Result<EvalProgram, SharedParseFailure> {
    let (statements, strict_types, native_generics) = crate::lower::lower_fragment_in_scope(
        &parser.tokens, &parser.token_lines, &parser.token_phpdoc,
        &parser.namespace, &parser.imports, parser.strict_types, parser.track_lines,
    )?;
    if parser.tokens.iter().any(|token| {
        matches!(token, TokenKind::Colon)
            || matches!(token, TokenKind::Ident(name) if name.eq_ignore_ascii_case("goto"))
    }) {
        jumps::validate_jump_scope(&statements).map_err(SharedParseFailure::InvalidJump)?;
    }
    Ok(parser.finish_program(statements).with_strict_types(strict_types).with_native_generic_syntax(native_generics))
}

/// Parses a token stream assembled by the caller, ending in an EOF token.
///
/// An included file's stream is built from several blocks and the inline HTML between them
/// (`crate::script_cache::segments::parse_script`), and has to reach the grammar as one
/// program so that a block may span the tags. `source_len` is the whole file's length.
#[cfg(test)]
pub(crate) fn parse_tokens(
    tokens: Vec<crate::lexer::Token>,
    source_len: usize,
) -> Result<EvalProgram, EvalParseError> {
    with_parser_stack(|| parse_runtime_tokens(tokens, source_len, true)).map_err(|diagnostic| diagnostic.error())
}

/// Like `parse_tokens`, with source-line markers and a positioned diagnostic.
pub(crate) fn parse_tokens_tracked(
    tokens: Vec<crate::lexer::Token>,
    source_len: usize,
) -> Result<EvalProgram, crate::errors::EvalParseDiagnostic> {
    with_parser_stack(|| parse_runtime_tokens(tokens, source_len, true))
}

/// Uses the shared AST pipeline for both fragments and tokenized script segments.
fn parse_runtime_tokens(
    tokens: Vec<crate::lexer::Token>,
    source_len: usize,
    track_lines: bool,
) -> Result<EvalProgram, crate::errors::EvalParseDiagnostic> {
    let mut parser = FragmentInput::new(tokens, source_len);
    if track_lines {
        parser = parser.tracking_source_lines();
    }
    lower_shared_program(&parser).map_err(|failure| {
        // php refuses the value while compiling the fragment: a fatal, not a syntax error.
        if let SharedParseFailure::Syntax(error) = &failure {
            if error.message == "strict_types declaration must have 0 or 1 as its value" {
                return crate::errors::EvalParseDiagnostic::new(
                    crate::errors::EvalParseError::CompileFatal,
                    i64::from(error.span.line),
                    &error.message,
                );
            }
        }
        let ordinal = match &failure {
            // php's grammar has no rule for `1 = 2`, so it stops on the `=` after the literal,
            // not on the literal the parser rejected as a target.
            SharedParseFailure::Syntax(error) if error.message == "Invalid assignment target" => {
                let start = usize::try_from(error.span.col).ok().map_or(0, |col| col.saturating_sub(1));
                const ASSIGNMENTS: [&str; 14] = [
                    "=", "+=", "-=", "*=", "**=", "/=", ".=", "%=", "&=", "|=", "^=", "<<=", ">>=", "??=",
                ];
                parser.tokens.iter().enumerate().skip(start).find_map(|(index, token)| {
                    let text = token.php_description();
                    ASSIGNMENTS.iter().any(|op| text == format!("token \"{op}\"")).then_some(index + 1)
                }).or_else(|| usize::try_from(error.span.col).ok())
            }
            SharedParseFailure::Syntax(error) => usize::try_from(error.span.col).ok(),
            _ => None,
        };
        parser.diagnostic(failure.eval_error(&parser.tokens), ordinal)
    })
}

/// Uses an explicit stack because native coroutine switches do not update OS-thread stack bounds.
/// Parsing invokes no PHP callbacks; the temporary stack ends before interpreter execution begins.
fn with_parser_stack<R>(parse: impl FnOnce() -> R) -> R {
    stacker::grow(PARSER_STACK_BYTES, parse)
}

/// Parses an eval fragment the interpreter will run: statements carry their source lines and a
/// refusal names the line and token it stopped on.
pub fn parse_eval_fragment(code: &[u8]) -> Result<EvalProgram, crate::errors::EvalParseDiagnostic> {
    if crate::lexer::contains_php_open_tag(code) {
        return Err(crate::errors::EvalParseDiagnostic::at_source_end(
            EvalParseError::PhpOpenTag, code, "token \"<\"",
        ));
    }
    let source = crate::lexer::normalize_binary_source(code);
    let tokens = tokenize(&source).map_err(|error| crate::errors::EvalParseDiagnostic::new(error, 1, ""))?;
    parse_tokens_tracked(tokens, code.len())
}

/// Parses a whole PHP source file, inline HTML and every `<?php … ?>` block, into one program.
pub fn parse_source_file(code: &[u8]) -> Result<EvalProgram, crate::errors::EvalParseDiagnostic> {
    let tokens = crate::lexer::tokenize_script(code)
        .map_err(|error| crate::errors::EvalParseDiagnostic::new(error, 1, ""))?;
    parse_tokens_tracked(tokens, code.len())
}
