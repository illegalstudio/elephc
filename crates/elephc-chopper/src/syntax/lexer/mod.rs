//! Purpose:
//! Provides the public lexer entry point from PHP source text to spanned tokens.
//! Keeps token definitions public while hiding cursor and scanning helpers.
//!
//! Called from:
//! - `crate::pipeline::compile()` and `crate::resolver::files::parse_file()`.
//!
//! Key details:
//! - Every emitted token carries a span used later for parser and semantic diagnostics.
//! - A reserved word glued into a qualified name (`Default\Palette`) is emitted as an
//!   identifier, as PHP 8 lexes the whole name as one token (see `qualified_names`).

mod cursor;
mod literals;
/// Rewrites reserved words that are segments of a qualified name into identifiers.
mod qualified_names;
mod scan;
/// Lexer token module.
pub mod token;

pub use token::{SpannedToken, Token, TokenMetadata};

/// Returns true when a PHP keyword terminates a numeric literal glued to it.
///
/// The eval lexer shares this rule so `1and 2` and `1instanceof X` tokenize like PHP,
/// while an ordinary identifier suffix (`123abc`) is still an invalid number.
pub fn number_terminates_at_reserved_word(word: &str) -> bool {
    literals::numbers::is_reserved_word_after_number(word)
}

pub(crate) use cursor::Cursor;
pub(crate) use qualified_names::has_glued_name_suffix;
pub(crate) use literals::word_token;
pub(crate) use literals::{
    decode_backtick_body, decode_double_quoted_body, scan_heredoc, single_quoted_token,
};
pub(crate) use scan::{byte_token, operator_token};

use crate::syntax::errors::CompileError;
use crate::syntax::source::SourceMode;
/// Tokenizes PHP source text into a stream of spanned tokens.
///
/// Entry point for the lexer pipeline. Requires the source to begin with `<?php`.
/// Each token carries a `Span` (line, column) used for parser diagnostics.
///
/// Returns `Err` if the source is missing the opening `<?php` tag or contains
/// an unterminated string literal.
pub fn tokenize(source: &str) -> Result<Vec<SpannedToken>, CompileError> {
    tokenize_with_mode(source, SourceMode::Php)
}

/// Tokenizes source text according to one explicit physical-file source mode.
///
/// PHP mode requires the normal opening tag. LFC mode treats the complete
/// source as code and synthesizes the structural open-tag token consumed by
/// the shared parser, preserving the original source coordinates.
pub fn tokenize_with_mode(
    source: &str,
    mode: SourceMode,
) -> Result<Vec<SpannedToken>, CompileError> {
    scan::scan_tokens_in_source(source, mode, 0)
}

/// Tokenizes an included physical file with a source identity carried by every span.
pub fn tokenize_with_mode_and_source_id(
    source: &str,
    mode: SourceMode,
    source_id: u32,
) -> Result<Vec<SpannedToken>, CompileError> {
    scan::scan_tokens_in_source(source, mode, source_id)
}
