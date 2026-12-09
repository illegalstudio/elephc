//! Purpose:
//! Adapts Chopper's source-preserving scan for the eval parser.
//!
//! Called from:
//! - `crate::parser::parse_fragment()` and runtime file loading.
//!
//! Key details:
//! - Original spelling is retained for keywords and decoded string values match Magician.
//! - Runtime lexical errors retain their EvalParseError category.

use elephc_chopper::scanner::{decode_single_quoted, scan_runtime, token_name};
use elephc_builtin_contract::string_literal::push_escaped_byte;

use crate::errors::EvalParseError;

use super::{Token, TokenKind, decode::{decode_double_quoted, decode_number, eval_operator, magic_const_token}, strings::{decode_heredoc, push_source_char}};

/// Tokenizes an eval fragment that starts inside PHP mode.
pub(super) fn tokenize_fragment(source: &str) -> Result<Vec<Token>, EvalParseError> {
    tokenize(source.as_bytes(), false, 0)
}

/// Returns the line an unterminated `/*` comment opened on, counted from `first_line`.
///
/// PHP reports `Unterminated comment starting line N` at that line, not at the end of the source.
/// Answers `None` when the fragment does not end in an unterminated comment.
pub(crate) fn unterminated_comment_line(source: &str, first_line: i64) -> Option<i64> {
    let scan = scan_runtime(source.as_bytes(), false).ok()?;
    let mut found = None;
    for token in scan.tokens {
        if !matches!(token_name(token.id), Some("T_COMMENT" | "T_DOC_COMMENT")) {
            continue;
        }
        let text = source.get(token.pos..token.pos + token.len)?;
        if text.starts_with("/*") && !text[2..].ends_with("*/") {
            found = Some(token.line as i64 + first_line - 1);
        }
    }
    found
}

/// Scans a PHP file beginning in HTML mode with its original source line numbering.
///
/// The CLI drops a leading `#!` line from every file it compiles, an include alike; a web SAPI
/// emits it as inline HTML. The scan starts after that line and shifts every token line by the
/// skipped line break, so lines stay physical file lines, as php reports them. Without this a
/// console entry that Symfony Runtime re-requires through `$_SERVER['SCRIPT_FILENAME']` printed
/// its shebang once OPcache was enabled.
pub(crate) fn tokenize_script(source: &[u8]) -> Result<Vec<Token>, EvalParseError> {
    // A byte that is not valid UTF-8 reaches the scanner as a private-use marker (`binary`).
    let normalized = super::binary::normalize_binary_source(source);
    let source = normalized.as_bytes();
    if source.starts_with(b"#!") && crate::eval_php_profile::eval_skips_leading_shebang() {
        return match source.iter().position(|byte| *byte == b'\n') {
            Some(end) => tokenize(&source[end + 1..], true, 1),
            None => tokenize(&[], true, 0),
        };
    }
    tokenize(source, true, 0)
}

/// Adapts Chopper code and HTML tokens to the input required by the runtime grammar.
fn tokenize(source: &[u8], file: bool, line_offset: i64) -> Result<Vec<Token>, EvalParseError> {
    let scan = scan_runtime(source, file).map_err(|_| EvalParseError::UnsupportedConstruct)?;
    let mut tokens = Vec::new();
    let mut html_origin = None;
    let mut text_cursor = TextCursor::new(source);
    let mut raw = scan.tokens.into_iter().peekable();
    while let Some(token) = raw.next() {
        let line = token.line as i64 + line_offset;
        let name = token_name(token.id);
        if name == Some("T_INLINE_HTML") {
            let line = if file { line } else { html_origin.ok_or(EvalParseError::UnexpectedToken)? };
            push_inline_html(&mut tokens, &source[token.pos..token.pos + token.len], line);
            continue;
        }
        let rest = text_cursor.at(token.pos).ok_or(EvalParseError::InvalidUtf8)?;
        let text = rest.get(..token.len).ok_or(EvalParseError::UnexpectedToken)?;
        // `b"…"`, `b'…'` and `b<<<X` are the quoted forms with a binary marker in front; the
        // marker changes nothing in a PHP 8 string, so the literal is decoded without it.
        let shift = usize::from(
            matches!(name, Some("T_CONSTANT_ENCAPSED_STRING" | "T_START_HEREDOC") | None)
                && matches!(text.as_bytes(), [b'b' | b'B', b'"' | b'\'' | b'<', ..]),
        );
        let (text, rest) = (&text[shift..], &rest[shift..]);
        let kind = match name {
            Some("T_WHITESPACE") => continue,
            Some("T_COMMENT" | "T_DOC_COMMENT")
                if text.starts_with("/*") && !text[2..].ends_with("*/") =>
            {
                return Err(EvalParseError::UnterminatedComment);
            }
            Some("T_COMMENT") if !text.starts_with("/**") => continue,
            Some("T_COMMENT" | "T_DOC_COMMENT") => TokenKind::DocComment(text.to_owned()),
            Some("T_CLOSE_TAG") => {
                html_origin = Some(line);
                TokenKind::Semicolon
            }
            Some("T_OPEN_TAG") => {
                if !file {
                    html_origin.take().ok_or(EvalParseError::UnexpectedToken)?;
                }
                continue;
            }
            Some("T_OPEN_TAG_WITH_ECHO") => {
                let line = if file { line } else { html_origin.take().ok_or(EvalParseError::UnexpectedToken)? };
                tokens.push(Token::new(TokenKind::Ident("echo".to_owned()), line));
                continue;
            }
            // php accepts every byte from 0x80 up in a variable name (`$città`), as in any name.
            Some("T_VARIABLE") => TokenKind::DollarIdent(text[1..].to_owned()),
            // `::${expr}` names a static property; anywhere else `$` is the sigil of a variable
            // variable (`$$name`, `${expr}`) and the grammar reads what follows.
            None if text == "$" && matches!(tokens.last().map(Token::kind), Some(TokenKind::DoubleColon))
                && raw.peek().is_some_and(|next| {
                    next.pos == token.pos + 1 && next.len == 1 && source[next.pos] == b'{'
                }) => {
                raw.next();
                TokenKind::DollarLBrace
            }
            None if text == "$"
                && raw.peek().is_some_and(|next| {
                    next.pos == token.pos + 1
                        && (matches!(source[next.pos], b'$' | b'{')
                            || token_name(next.id) == Some("T_VARIABLE"))
                }) => TokenKind::Dollar,
            None if text == "$" => return Err(EvalParseError::ExpectedVariable),
            Some("T_NAME_QUALIFIED" | "T_NAME_FULLY_QUALIFIED" | "T_NAME_RELATIVE") => {
                push_qualified_name(&mut tokens, text, line);
                continue;
            }
            Some("T_FILE" | "T_DIR" | "T_LINE" | "T_FUNC_C" | "T_CLASS_C" | "T_METHOD_C" | "T_NS_C" | "T_TRAIT_C") => {
                magic_const_token(text, line).ok_or(EvalParseError::UnexpectedToken)?
            }
            Some("T_LNUMBER" | "T_DNUMBER") => {
                decode_number(text).ok_or(EvalParseError::InvalidNumber)?
            }
            Some("T_ATTRIBUTE") => TokenKind::AttributeStart,
            Some(
                "T_ARRAY_CAST" | "T_BOOL_CAST" | "T_DOUBLE_CAST" | "T_INT_CAST" | "T_STRING_CAST" | "T_OBJECT_CAST" | "T_UNSET_CAST"
                | "T_PUBLIC_SET" | "T_PROTECTED_SET" | "T_PRIVATE_SET"
            ) => {
                let (visibility, inner) = text.strip_suffix(')').and_then(|body| body.split_once('('))
                    .ok_or(EvalParseError::UnexpectedToken)?;
                if !visibility.is_empty() {
                    tokens.push(Token::new(TokenKind::Ident(visibility.to_owned()), line));
                }
                tokens.push(Token::new(TokenKind::LParen, line));
                tokens.push(Token::new(TokenKind::Ident(inner.trim().to_owned()), line));
                tokens.push(Token::new(TokenKind::RParen, line));
                continue;
            }
            // `??=` is one token once something precedes it to assign to; one that opens the
            // stream has no assignee and keeps the shared scan's two-token spelling.
            Some("T_COALESCE_EQUAL") if text == "??=" && !tokens.is_empty() => TokenKind::QuestionQuestionEqual,
            Some("T_COALESCE_EQUAL" | "T_IS_NOT_EQUAL" | "T_PIPE") if matches!(text, "??=" | "<>" | "|>") => {
                let (first, second) = match text {
                    "??=" => (TokenKind::QuestionQuestion, TokenKind::Equal),
                    "<>" => (TokenKind::Less, TokenKind::Greater),
                    _ => (TokenKind::Pipe, TokenKind::Greater),
                };
                tokens.push(Token::new(first, line));
                tokens.push(Token::new(second, line));
                continue;
            }
            Some("T_CONSTANT_ENCAPSED_STRING") if text.starts_with('"') => {
                let (literal_tokens, length) = decode_double_quoted(text, line)?;
                if length != text.len() {
                    return Err(EvalParseError::UnexpectedToken);
                }
                tokens.extend(literal_tokens);
                continue;
            }
            Some("T_START_HEREDOC") => {
                let (literal_tokens, length) = decode_heredoc(rest, line)?;
                let end = token.pos + shift + length;
                skip_through(&mut raw, end)?;
                tokens.extend(literal_tokens);
                continue;
            }
            None if text == "\"" => {
                let (literal_tokens, length) = decode_double_quoted(rest, line)?;
                let end = token.pos + shift + length;
                loop {
                    let part = raw.next().ok_or(EvalParseError::UnterminatedString)?;
                    let part_end = part.pos + part.len;
                    if part_end >= end {
                        if part_end != end {
                            return Err(EvalParseError::UnexpectedToken);
                        }
                        break;
                    }
                }
                tokens.extend(literal_tokens);
                continue;
            }
            Some("T_ENCAPSED_AND_WHITESPACE") if text.starts_with('\'') => {
                return Err(EvalParseError::UnterminatedString);
            }
            Some("T_CONSTANT_ENCAPSED_STRING") => {
                let body = text.strip_prefix('\'').and_then(|body| body.strip_suffix('\''))
                    .ok_or(EvalParseError::UnexpectedToken)?;
                let mut literal = String::with_capacity(body.len());
                // Already escaped by the shared decoder; only binary markers remain to turn into bytes.
                for ch in decode_single_quoted(body).chars() {
                    match super::binary::marker_byte(ch) {
                        Some(byte) => push_escaped_byte(byte, &mut literal),
                        None => literal.push(ch),
                    }
                }
                TokenKind::String(literal)
            }
            Some(_) if php_label(text) => {
                magic_const_token(text, line).unwrap_or_else(|| TokenKind::Ident(text.to_owned()))
            }
            _ => operator_or_punctuation(text).ok_or(EvalParseError::UnexpectedToken)?,
        };
        tokens.push(Token::new(kind, line));
    }
    let eof_line = source.iter().filter(|&&byte| byte == b'\n').count() as i64 + 1;
    tokens.push(Token::new(TokenKind::Eof, eof_line));
    Ok(tokens)
}

/// Drops the scanner's tokens that lie inside one literal this adapter decoded itself.
fn skip_through(
    raw: &mut std::iter::Peekable<impl Iterator<Item = elephc_chopper::scanner::Token>>,
    end: usize,
) -> Result<(), EvalParseError> {
    loop {
        let part = raw.next().ok_or(EvalParseError::UnterminatedString)?;
        let part_end = part.pos + part.len;
        if part_end >= end {
            return if part_end == end { Ok(()) } else { Err(EvalParseError::UnexpectedToken) };
        }
    }
}

/// Tracks a UTF-8 run so decoding PHP tokens never rescans the remaining file.
struct TextCursor<'a> {
    chunks: std::str::Utf8Chunks<'a>,
    valid: &'a str,
    valid_start: usize,
    next_start: usize,
}

impl<'a> TextCursor<'a> {
    /// Starts before the first UTF-8 run.
    fn new(source: &'a [u8]) -> Self {
        Self { chunks: source.utf8_chunks(), valid: "", valid_start: 0, next_start: 0 }
    }

    /// Returns the valid source tail containing the next PHP token.
    fn at(&mut self, position: usize) -> Option<&'a str> {
        while position >= self.next_start {
            let chunk = self.chunks.next()?;
            self.valid = chunk.valid();
            self.valid_start = self.next_start;
            self.next_start += self.valid.len() + chunk.invalid().len();
        }
        let offset = position.checked_sub(self.valid_start)?;
        if offset >= self.valid.len() {
            return None;
        }
        self.valid.get(offset..)
    }
}

/// Emits inline HTML without changing any bytes, including invalid UTF-8.
fn push_inline_html(tokens: &mut Vec<Token>, html: &[u8], line: i64) {
    let mut text = String::with_capacity(html.len());
    for chunk in html.utf8_chunks() {
        for ch in chunk.valid().chars() {
            push_source_char(ch, &mut text);
        }
        for &byte in chunk.invalid() {
            push_escaped_byte(byte, &mut text);
        }
    }
    tokens.push(Token::new(TokenKind::Ident("echo".to_owned()), line));
    tokens.push(Token::new(TokenKind::String(text), line));
    tokens.push(Token::new(TokenKind::Semicolon, line));
}

/// Expands an already scanned qualified name into Magician's compatibility token format.
fn push_qualified_name(tokens: &mut Vec<Token>, name: &str, line: i64) {
    let mut segments = name.split('\\').peekable();
    while let Some(segment) = segments.next() {
        if !segment.is_empty() {
            let kind = magic_const_token(segment, line).unwrap_or_else(|| {
                if segments.peek().is_some() && !segment.eq_ignore_ascii_case("namespace")
                    && crate::parser::is_reserved_word(segment)
                {
                    TokenKind::ReservedNameHead(segment.to_owned())
                } else {
                    TokenKind::Ident(segment.to_owned())
                }
            });
            tokens.push(Token::new(kind, line));
        }
        if segments.peek().is_some() {
            tokens.push(Token::new(TokenKind::Backslash, line));
        }
    }
}

/// Recognizes a PHP label: a letter, underscore or any byte from 0x80 up, then those or digits.
fn php_label(text: &str) -> bool {
    let mut chars = text.chars();
    chars.next().is_some_and(super::decode::is_ident_start)
        && chars.all(|ch| super::decode::is_ident_start(ch) || ch.is_ascii_digit())
}

/// Adapts the original spelling of operators and punctuation in the shared subset.
fn operator_or_punctuation(text: &str) -> Option<TokenKind> {
    if let Some((op, len)) = eval_operator(text.as_bytes()) {
        return (len == text.len()).then_some(op);
    }
    Some(match text {
        "+" => TokenKind::Plus,
        "-" => TokenKind::Minus,
        "*" => TokenKind::Star,
        "/" => TokenKind::Slash,
        "%" => TokenKind::Percent,
        "!" => TokenKind::Bang,
        "~" => TokenKind::Tilde,
        "@" => TokenKind::At,
        "." => TokenKind::Dot,
        "=" => TokenKind::Equal,
        "<" => TokenKind::Less,
        ">" => TokenKind::Greater,
        "&" => TokenKind::Ampersand,
        "|" => TokenKind::Pipe,
        "^" => TokenKind::Caret,
        "?" => TokenKind::Question,
        ":" => TokenKind::Colon,
        "\\" => TokenKind::Backslash,
        "(" => TokenKind::LParen,
        ")" => TokenKind::RParen,
        "[" => TokenKind::LBracket,
        "]" => TokenKind::RBracket,
        "{" => TokenKind::LBrace,
        "}" => TokenKind::RBrace,
        "," => TokenKind::Comma,
        ";" => TokenKind::Semicolon,
        _ => return None,
    })
}
