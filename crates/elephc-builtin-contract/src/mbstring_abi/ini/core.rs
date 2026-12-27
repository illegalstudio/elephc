//! Purpose:
//! Declares the Core INI settings shared by mbstring query parsing and the HTTP response:
//! encodings, response defaults, output buffering, and the input limits.
//!
//! Called from:
//! - Compiler startup selection and the shared Core request-state provider.
//!
//! Key details:
//! - Raw defaults and access masks follow PHP 8.5; names use exact byte matching.
//! - These are Core directives, independent of the mbstring extension's own catalog.

use super::catalog::Directive;

/// Stable indices in sorted Core directive storage.
#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(usize)]
pub enum Key {
    Separators, DefaultCharset, DefaultMimetype, DisplayErrors, ExposePhp, FilterDefault, FilterFlags,
    InputEncoding, InternalEncoding, MaxNesting, MaxVariables, OpenBaseDir, OutputBuffering, OutputEncoding,
}

/// Core declarations needed by the query parser, its diagnostic policy, and the response.
/// Sorted by name and indexed by `Key as usize`.
pub const DIRECTIVES: [Directive; 14] = [
    Directive { name: "arg_separator.input", default: Some("&"), access: 6 },
    Directive { name: "default_charset", default: Some("UTF-8"), access: 7 },
    Directive { name: "default_mimetype", default: Some("text/html"), access: 7 },
    Directive { name: "display_errors", default: Some("1"), access: 7 },
    Directive { name: "expose_php", default: Some("1"), access: 4 },
    Directive { name: "filter.default", default: Some("unsafe_raw"), access: 6 },
    Directive { name: "filter.default_flags", default: Some(""), access: 6 },
    // The three encodings have no value in PHP until one is configured; they then replace
    // `default_charset` for their own direction.
    Directive { name: "input_encoding", default: None, access: 7 },
    Directive { name: "internal_encoding", default: None, access: 7 },
    Directive { name: "max_input_nesting_level", default: Some("64"), access: 6 },
    Directive { name: "max_input_vars", default: Some("1000"), access: 6 },
    // PHP_INI_ALL: php-src's ext/curl checks read it through PG(open_basedir) and the
    // fixture `ini_set("open_basedir", …)` changes it at run time. The catalog default is
    // PHP's empty value (no restriction).
    Directive { name: "open_basedir", default: Some(""), access: 7 },
    Directive { name: "output_buffering", default: Some("0"), access: 6 },
    Directive { name: "output_encoding", default: None, access: 7 },
];

/// Core startup handler order, before extension INI registration.
pub const REGISTRATION_ORDER: [Key; 14] = [
    Key::DisplayErrors, Key::ExposePhp, Key::OutputBuffering, Key::Separators, Key::DefaultCharset, Key::DefaultMimetype,
    Key::InternalEncoding, Key::InputEncoding, Key::OutputEncoding, Key::FilterDefault, Key::FilterFlags,
    Key::MaxNesting, Key::MaxVariables, Key::OpenBaseDir,
];

/// Reports whether php-src's handler accepts `value` for a response default (`default_charset`
/// and `default_mimetype`), which must stay on one header line.
pub fn response_default_is_valid(value: &[u8]) -> bool {
    !value.iter().any(|byte| matches!(byte, 0 | b'\r' | b'\n'))
}

/// Parses the Core `display_errors` directive into php's display mode.
///
/// `0` disables the display copy, `1` renders it through the output layer (the CLI
/// default), `2` sends it to stderr. Textual modes and php's unsigned-byte C integer
/// conversion are both honoured, and an unparsable value keeps the enabled mode.
pub fn display_errors_mode(input: &[u8]) -> u8 {
    let names = [b"on".as_slice(), b"yes", b"true", b"stdout"];
    if names.iter().any(|name| input.eq_ignore_ascii_case(name)) {
        return 1;
    }
    if input.eq_ignore_ascii_case(b"stderr") {
        return 2;
    }
    let digits: Vec<u8> = input
        .iter()
        .copied()
        .skip_while(|byte| byte.is_ascii_whitespace())
        .take_while(|byte| byte.is_ascii_digit())
        .collect();
    let mode = digits
        .iter()
        .fold(0u8, |value, digit| value.wrapping_mul(10).wrapping_add(digit - b'0'));
    if mode > 2 { 1 } else { mode }
}

/// Looks up a supported Core directive without accepting case changes or embedded NUL suffixes.
pub fn lookup(name: &[u8]) -> Option<Key> {
    REGISTRATION_ORDER.into_iter().find(|key| DIRECTIVES[*key as usize].name.as_bytes() == name)
}
