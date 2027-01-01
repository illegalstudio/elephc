//! Purpose:
//! Decodes the scalar values and operator shapes used by EvalIR.
//!
//! Called from:
//! - The projection of Chopper's runtime tokens.
//!
//! Key details:
//! - String and number boundaries are discovered by Chopper.
//! - The cursor decodes one literal and its interpolation values.

use elephc_chopper::scanner::{operator, Operator};

use super::{Token, TokenKind};
use crate::errors::EvalParseError;
use crate::eval_ir::EvalMagicConst;

/// Converts a scanned numeric literal, rejecting a following identifier or digit.
pub(super) fn decode_number(text: &str, after: &str) -> Option<TokenKind> {
    if after.chars().next().is_some_and(|ch| ch.is_alphanumeric() || ch == '_') {
        return None;
    }
    let digits = text.replace('_', "");
    let radix = match digits.as_bytes() {
        [b'0', b'x' | b'X', ..] => Some(16),
        [b'0', b'o' | b'O', ..] => Some(8),
        [b'0', b'b' | b'B', ..] => Some(2),
        _ => None,
    };
    if let Some(radix) = radix {
        return Some(eval_radix_int_or_float(&digits[2..], radix));
    }
    if !digits.contains(['.', 'e', 'E']) {
        if digits.len() > 1 && digits.starts_with('0') {
            let octal = &digits[1..];
            return octal.bytes().all(|digit| matches!(digit, b'0'..=b'7'))
                .then(|| eval_radix_int_or_float(octal, 8));
        }
        if let Ok(value) = digits.parse::<i64>() {
            return Some(TokenKind::Int(value));
        }
    }
    digits.parse::<f64>().ok().map(TokenKind::Float)
}

/// Decodes one double-quoted literal and returns its extent with the eval tokens.
pub(super) fn decode_double_quoted(text: &str, line: i64) -> Result<(Vec<Token>, usize), EvalParseError> {
    let mut lexer = LiteralCursor::new(text);
    let tokens = lexer.lex_double_quoted(line)?;
    Ok((tokens, lexer.pos))
}

/// Expands a backtick command string, returning its tokens and byte length.
pub(super) fn decode_backtick(text: &str, line: i64) -> Result<(Vec<Token>, usize), EvalParseError> {
    let mut lexer = LiteralCursor::new(text);
    let tokens = lexer.lex_backtick(line)?;
    Ok((tokens, lexer.pos))
}

/// Expands a dedented heredoc body into its literal or interpolation token stream.
pub(super) fn decode_heredoc_body(body: &str, line: i64) -> Result<Vec<Token>, EvalParseError> {
    LiteralCursor::new(body).lex_heredoc(line)
}

/// A cursor over the bytes of a scanned literal.
pub(super) struct LiteralCursor<'a> {
    source: &'a str,
    pos: usize,
}

impl<'a> LiteralCursor<'a> {
    /// Creates a cursor at the start of the literal.
    fn new(source: &'a str) -> Self {
        Self {
            source,
            pos: 0,
        }
    }

    /// Reads a PHP identifier body at the current byte offset.
    pub(super) fn lex_ident(&mut self) -> String {
        let mut ident = String::new();
        while let Some(ch) = self.peek_char() {
            if !is_ident_continue(ch) {
                break;
            }
            ident.push(ch);
            self.bump_char();
        }
        ident
    }

    /// Returns the source tail at the current character boundary.
    pub(super) fn remaining(&self) -> &'a str {
        &self.source[self.pos..]
    }

    /// Consumes a known byte range within the literal.
    pub(super) fn skip_bytes(&mut self, len: usize) {
        self.pos += len;
    }

    /// Returns the current char without advancing.
    pub(super) fn peek_char(&self) -> Option<char> {
        self.source[self.pos..].chars().next()
    }

    /// Returns the char after the current char without advancing.
    pub(super) fn peek_next_char(&self) -> Option<char> {
        let mut chars = self.source[self.pos..].chars();
        chars.next()?;
        chars.next()
    }

    /// Returns the char `offset` positions ahead of the cursor without advancing.
    ///
    /// `offset` 0 is the current char, so this generalizes `peek_char`/`peek_next_char`
    /// for the three-character lookahead that `"$obj->prop"` interpolation needs.
    pub(super) fn peek_nth_char(&self, offset: usize) -> Option<char> {
        self.source[self.pos..].chars().nth(offset)
    }

    /// Advances by one UTF-8 char.
    pub(super) fn bump_char(&mut self) {
        if let Some(ch) = self.peek_char() {
            self.pos += ch.len_utf8();
        }
    }
}

/// Adapts Chopper's operator boundaries to the token shapes consumed by the eval parser.
pub(super) fn eval_operator(source: &[u8]) -> Option<(TokenKind, usize)> {
    let (op, len) = operator(source)?;
    let kind = match op {
        Operator::QuestionQuestionAssign => TokenKind::QuestionQuestionEqual,
        // These spellings were separate punctuation in the eval token stream.
        Operator::LessGreater | Operator::PipeArrow => return None,
        Operator::StarStarAssign => TokenKind::StarStarEqual,
        Operator::Ellipsis => TokenKind::Ellipsis,
        Operator::Spaceship => TokenKind::Spaceship,
        Operator::EqualEqualEqual => TokenKind::EqualEqualEqual,
        Operator::NotEqualEqual => TokenKind::NotEqualEqual,
        Operator::LessLessAssign => TokenKind::LessLessEqual,
        Operator::GreaterGreaterAssign => TokenKind::GreaterGreaterEqual,
        Operator::QuestionArrow => TokenKind::QuestionArrow,
        Operator::StarStar => TokenKind::StarStar,
        Operator::PlusPlus => TokenKind::PlusPlus,
        Operator::MinusMinus => TokenKind::MinusMinus,
        Operator::DoubleArrow => TokenKind::FatArrow,
        Operator::LessEqual => TokenKind::LessEqual,
        Operator::GreaterEqual => TokenKind::GreaterEqual,
        Operator::EqualEqual => TokenKind::EqualEqual,
        Operator::NotEqual => TokenKind::NotEqual,
        Operator::PlusAssign => TokenKind::PlusEqual,
        Operator::MinusAssign => TokenKind::MinusEqual,
        Operator::StarAssign => TokenKind::StarEqual,
        Operator::SlashAssign => TokenKind::SlashEqual,
        Operator::DotAssign => TokenKind::DotEqual,
        Operator::PercentAssign => TokenKind::PercentEqual,
        Operator::AmpAssign => TokenKind::AmpEqual,
        Operator::PipeAssign => TokenKind::PipeEqual,
        Operator::CaretAssign => TokenKind::CaretEqual,
        Operator::AndAnd => TokenKind::AndAnd,
        Operator::OrOr => TokenKind::OrOr,
        Operator::QuestionQuestion => TokenKind::QuestionQuestion,
        Operator::DoubleColon => TokenKind::DoubleColon,
        Operator::Arrow => TokenKind::Arrow,
        Operator::LessLess => TokenKind::LessLess,
        Operator::GreaterGreater => TokenKind::GreaterGreater,
    };
    Some((kind, len))
}

/// Returns true for the first character of a PHP variable/function identifier.
pub(super) fn is_ident_start(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphabetic()
}

/// Returns true for subsequent characters in a PHP variable/function identifier.
fn is_ident_continue(ch: char) -> bool {
    is_ident_start(ch) || ch.is_ascii_digit()
}

/// Converts a PHP magic-constant identifier into a parser token when recognized.
pub(super) fn magic_const_token(name: &str, line: i64) -> Option<TokenKind> {
    let magic = if ident_eq(name, "__FILE__") {
        EvalMagicConst::File
    } else if ident_eq(name, "__DIR__") {
        EvalMagicConst::Dir
    } else if ident_eq(name, "__LINE__") {
        EvalMagicConst::Line(line)
    } else if ident_eq(name, "__FUNCTION__") {
        EvalMagicConst::Function
    } else if ident_eq(name, "__CLASS__") {
        EvalMagicConst::Class
    } else if ident_eq(name, "__METHOD__") {
        EvalMagicConst::Method
    } else if ident_eq(name, "__NAMESPACE__") {
        EvalMagicConst::Namespace
    } else if ident_eq(name, "__TRAIT__") {
        EvalMagicConst::Trait
    } else {
        return None;
    };
    Some(TokenKind::Magic(magic))
}

/// Compares a source identifier to a PHP keyword using ASCII case-insensitive rules.
fn ident_eq(actual: &str, expected: &str) -> bool {
    actual.eq_ignore_ascii_case(expected)
}

/// Converts radix digits to an integer, or to a float when they overflow `i64`.
///
/// PHP promotes an over-large literal in any base to a float rather than rejecting it, so the
/// accumulation mirrors the compiler's `radix_digits_to_float`.
fn eval_radix_int_or_float(digits: &str, radix: u32) -> TokenKind {
    if let Ok(value) = i64::from_str_radix(digits, radix) {
        return TokenKind::Int(value);
    }
    let radix_float = f64::from(radix);
    let mut value = 0.0_f64;
    for ch in digits.chars() {
        let digit = ch
            .to_digit(radix)
            .expect("scanner only passes digits valid for this radix");
        value = value * radix_float + f64::from(digit);
    }
    TokenKind::Float(value)
}
