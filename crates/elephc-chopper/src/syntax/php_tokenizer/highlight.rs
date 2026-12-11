//! Purpose:
//! Builds the flat token snapshot the compiled runtime's `highlight_*()` and
//! `php_strip_whitespace()` routines walk, from Zend's `lex_scan()` view of the source.
//!
//! Called from:
//! - The tokenizer bridge's `elephc_tokenizer_highlight_scan` / `_release` exports, which
//!   compiled programs publish into the runtime's scan slots.
//! - Magician, which installs these two functions into the same slots for `eval()`.
//!
//! Key details:
//! - `HighlightScan` is `#[repr(C)]`: the runtime reads its first three words (the words
//!   pointer, the token count and the warning count) and never the owned storage after them.
//! - The words are `[id, pos, len, kind]` per token, then `[pos, severity, message,
//!   message_len]` per warning; positions and lengths are byte offsets into the scanned source,
//!   which the snapshot never borrows. `kind` is what `zend_highlight()` and `zend_strip()`
//!   branch on: a colour index (the `highlight.*` directives in name order), whitespace, or
//!   the end of a heredoc, which `zend_strip()` follows with a newline.
//! - These functions carry no symbol name of their own: both the bridge and Magician embed
//!   this crate, so they export C wrappers that pass their host's charge function.
//! - The scan is charged against the host's `memory_limit` before it is made: the scanner's
//!   lists while they grow (given back once the snapshot is built), then the snapshot itself
//!   (given back by [`highlight_release`]). PHP's `zend_highlight()` keeps no token list, so a
//!   token-dense source needs more of the limit here than in PHP.

use std::mem::size_of;
use std::panic::{catch_unwind, AssertUnwindSafe};

use super::{tokenize_highlight_within, ChargeFn, ScanBudget};

use elephc_builtin_contract::token_const_id as id;

/// `highlight.comment`: `T_COMMENT` and `T_DOC_COMMENT`, which `zend_strip()` drops.
pub const KIND_COMMENT: i64 = 0;
/// `highlight.default`: the open and close tags, the magic constants, and every token that
/// carries a value (names, variables, numbers).
pub const KIND_DEFAULT: i64 = 1;
/// `highlight.html`: `T_INLINE_HTML`.
pub const KIND_HTML: i64 = 2;
/// `highlight.keyword`: every token without a value (keywords, operators, punctuation).
pub const KIND_KEYWORD: i64 = 3;
/// `highlight.string`: quoted strings and their fragments.
pub const KIND_STRING: i64 = 4;
/// `T_WHITESPACE`: written without a colour change, and folded to one space when stripped.
pub const KIND_WHITESPACE: i64 = 5;
/// `T_END_HEREDOC`: keyword-coloured; `zend_strip()` keeps the byte after it and a newline.
pub const KIND_END_HEREDOC: i64 = 6;

/// Tokens `zend_highlight()` colours with `highlight.default` by name.
const DEFAULT_TOKENS: [i64; 12] = [
    id("T_OPEN_TAG"),
    id("T_OPEN_TAG_WITH_ECHO"),
    id("T_CLOSE_TAG"),
    id("T_LINE"),
    id("T_FILE"),
    id("T_DIR"),
    id("T_TRAIT_C"),
    id("T_METHOD_C"),
    id("T_FUNC_C"),
    id("T_PROPERTY_C"),
    id("T_NS_C"),
    id("T_CLASS_C"),
];

/// Tokens the scanner returns with a value (`zendlval`), which `zend_highlight()`'s default
/// arm colours with `highlight.default`; every other token reads as a keyword.
const VALUE_TOKENS: [i64; 9] = [
    id("T_STRING"),
    id("T_VARIABLE"),
    id("T_NAME_FULLY_QUALIFIED"),
    id("T_NAME_QUALIFIED"),
    id("T_NAME_RELATIVE"),
    id("T_STRING_VARNAME"),
    id("T_LNUMBER"),
    id("T_DNUMBER"),
    id("T_NUM_STRING"),
];

// A misspelled token name resolves to -1: refuse it at compile time.
const _: () = {
    let mut index = 0;
    while index < DEFAULT_TOKENS.len() {
        assert!(DEFAULT_TOKENS[index] != -1, "a highlight default token is missing from the catalog");
        index += 1;
    }
    let mut index = 0;
    while index < VALUE_TOKENS.len() {
        assert!(VALUE_TOKENS[index] != -1, "a highlight value token is missing from the catalog");
        index += 1;
    }
    let named = [T_INLINE_HTML, T_COMMENT, T_DOC_COMMENT, T_ENCAPSED_AND_WHITESPACE, T_CONSTANT_ENCAPSED_STRING, T_WHITESPACE, T_END_HEREDOC];
    let mut index = 0;
    while index < named.len() {
        assert!(named[index] != -1, "a highlight kind token is missing from the catalog");
        index += 1;
    }
};

// The ids the kinds below branch on, resolved once at compile time.
const T_INLINE_HTML: i64 = id("T_INLINE_HTML");
const T_COMMENT: i64 = id("T_COMMENT");
const T_DOC_COMMENT: i64 = id("T_DOC_COMMENT");
const T_ENCAPSED_AND_WHITESPACE: i64 = id("T_ENCAPSED_AND_WHITESPACE");
const T_CONSTANT_ENCAPSED_STRING: i64 = id("T_CONSTANT_ENCAPSED_STRING");
const T_WHITESPACE: i64 = id("T_WHITESPACE");
const T_END_HEREDOC: i64 = id("T_END_HEREDOC");
/// The double quote that opens and closes an interpolated string.
const DOUBLE_QUOTE: i64 = b'"' as i64;

/// Returns the kind `zend_highlight()` and `zend_strip()` give a token id.
pub fn highlight_kind(token: i64) -> i64 {
    match token {
        T_INLINE_HTML => KIND_HTML,
        T_COMMENT | T_DOC_COMMENT => KIND_COMMENT,
        DOUBLE_QUOTE | T_ENCAPSED_AND_WHITESPACE | T_CONSTANT_ENCAPSED_STRING => KIND_STRING,
        T_WHITESPACE => KIND_WHITESPACE,
        T_END_HEREDOC => KIND_END_HEREDOC,
        _ if DEFAULT_TOKENS.contains(&token) || VALUE_TOKENS.contains(&token) => KIND_DEFAULT,
        _ => KIND_KEYWORD,
    }
}

/// One caller-owned flat scan, released once through [`highlight_release`].
#[repr(C)]
pub struct HighlightScan {
    /// The token words followed by the warning words.
    words: *const i64,
    /// The number of four-word tokens.
    token_count: i64,
    /// The number of four-word warnings after the tokens.
    warning_count: i64,
    /// Owns the words `words` points into.
    storage: Vec<i64>,
    /// Owns the warning texts the warning words point into.
    messages: Vec<Box<[u8]>>,
    /// Keeps the snapshot charged against the host's memory limit; dropped after the storage.
    charge: ScanBudget,
}

/// Builds a flat scan of `source` as `zend_highlight()` and `zend_strip()` read it, charging
/// the scanner's lists and then the snapshot through `charge` before they are made.
///
/// Fails with the byte count of the charge the host refused, or with zero when the source
/// exceeds the tokenizer's size limit; every charged byte is then given back.
fn build(source: &[u8], charge: ChargeFn) -> Result<HighlightScan, usize> {
    // Declared first, so the scanner's lists are freed before their charge is given back.
    let scanned = ScanBudget::new(charge);
    let output = tokenize_highlight_within(source, &scanned).map_err(|_| scanned.refused_bytes())?;
    let words = output.tokens.len() * 4 + output.warnings.len() * 4;
    let texts: usize = output.warnings.iter().map(|warning| warning.message.len()).sum();
    let kept = ScanBudget::new(charge);
    let footprint = size_of::<HighlightScan>()
        + words * size_of::<i64>()
        + output.warnings.len() * size_of::<Box<[u8]>>()
        + texts;
    if !kept.take(footprint) {
        return Err(kept.refused_bytes());
    }
    let mut storage = Vec::with_capacity(words);
    for token in &output.tokens {
        storage.extend([token.id, token.pos as i64, token.len as i64, highlight_kind(token.id)]);
    }
    let mut messages = Vec::with_capacity(output.warnings.len());
    for warning in output.warnings {
        let message = warning.message.into_bytes().into_boxed_slice();
        storage.extend([warning.pos as i64, warning.severity, message.as_ptr() as i64, message.len() as i64]);
        messages.push(message);
    }
    Ok(HighlightScan {
        words: storage.as_ptr(),
        token_count: output.tokens.len() as i64,
        warning_count: messages.len() as i64,
        storage,
        messages,
        charge: kept,
    })
}

/// Scans `len` bytes at `source` into a flat snapshot the caller releases once, charging it
/// through the host's `charge` function before it is made.
///
/// Answers null after a panic, for a null source with a nonzero length, for a source over the
/// tokenizer's size limit, or when the host refused a charge. Only for a refused charge does it
/// also write the refused byte count through a non-null `refused`, so the caller can fail as a
/// heap allocation over `memory_limit` does.
///
/// # Safety
/// A nonempty source must point to `len` readable bytes for the duration of the call, and a
/// non-null `refused` to one writable word.
pub unsafe fn highlight_scan(
    source: *const u8,
    len: usize,
    charge: ChargeFn,
    refused: *mut usize,
) -> *mut HighlightScan {
    catch_unwind(AssertUnwindSafe(|| {
        if source.is_null() && len != 0 {
            return std::ptr::null_mut();
        }
        let bytes = if len == 0 { &[][..] } else { unsafe { std::slice::from_raw_parts(source, len) } };
        match build(bytes, charge) {
            Ok(scan) => Box::into_raw(Box::new(scan)),
            Err(bytes) => {
                if bytes != 0 && !refused.is_null() {
                    unsafe { refused.write(bytes) };
                }
                std::ptr::null_mut()
            }
        }
    }))
    .unwrap_or(std::ptr::null_mut())
}

/// Releases a snapshot returned by [`highlight_scan`]; a null snapshot is ignored.
///
/// # Safety
/// `scan` must be null or a live snapshot from [`highlight_scan`], released only once.
pub unsafe extern "C" fn highlight_release(scan: *mut HighlightScan) {
    if scan.is_null() {
        return;
    }
    let _ = catch_unwind(AssertUnwindSafe(|| drop(unsafe { Box::from_raw(scan) })));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::any::Any;
    use std::cell::Cell;

    thread_local! {
        /// Bytes the counting host has charged and not yet been given back.
        static LIVE: Cell<usize> = const { Cell::new(0) };
        /// The counting host's limit.
        static LIMIT: Cell<usize> = const { Cell::new(usize::MAX) };
    }

    /// Gives a counting charge back when dropped.
    struct Owner(usize);

    impl Drop for Owner {
        /// Returns the owned bytes to the counting host.
        fn drop(&mut self) {
            LIVE.with(|live| live.set(live.get() - self.0));
        }
    }

    /// Charges nothing: the host of the tests that do not look at the charge.
    fn free(_: usize) -> Option<Box<dyn Any>> {
        Some(Box::new(()))
    }

    /// Charges `bytes` against the counting host's limit.
    fn counted(bytes: usize) -> Option<Box<dyn Any>> {
        let live = LIVE.with(Cell::get);
        if live + bytes > LIMIT.with(Cell::get) {
            return None;
        }
        LIVE.with(|cell| cell.set(live + bytes));
        Some(Box::new(Owner(bytes)))
    }

    /// Reads the words of a live snapshot as the runtime does: the three header words, then
    /// the token and warning words after them.
    fn words(scan: *mut HighlightScan) -> (Vec<[i64; 4]>, Vec<(i64, i64, Vec<u8>)>) {
        let header = unsafe { std::slice::from_raw_parts(scan as *const i64, 3) };
        let (words, tokens, warnings) = (header[0] as *const i64, header[1] as usize, header[2] as usize);
        let all = unsafe { std::slice::from_raw_parts(words, tokens * 4 + warnings * 4) };
        let token_words = all[..tokens * 4].chunks(4).map(|t| [t[0], t[1], t[2], t[3]]).collect();
        let warning_words = all[tokens * 4..]
            .chunks(4)
            .map(|w| {
                let text = unsafe { std::slice::from_raw_parts(w[2] as *const u8, w[3] as usize) };
                (w[0], w[1], text.to_vec())
            })
            .collect();
        (token_words, warning_words)
    }

    /// Verifies the header and token words match the scanner's tokens for a small source,
    /// with ids, byte positions and lengths in source order.
    #[test]
    fn snapshot_words_follow_the_scanner_tokens() {
        let source = b"<?php echo 1;";
        let scan = unsafe { highlight_scan(source.as_ptr(), source.len(), free, std::ptr::null_mut()) };
        assert!(!scan.is_null());
        let (tokens, warnings) = words(scan);
        let expected: Vec<[i64; 4]> = super::super::tokenize_highlight(source)
            .unwrap()
            .tokens
            .iter()
            .map(|t| [t.id, t.pos as i64, t.len as i64, highlight_kind(t.id)])
            .collect();
        assert_eq!(tokens, expected);
        assert_eq!(tokens.len(), 5);
        assert!(warnings.is_empty());
        unsafe { highlight_release(scan) };
    }

    /// Verifies the source after `__halt_compiler();` stays PHP tokens, as Zend's `lex_scan()`
    /// loop in `zend_highlight()` reads it, where `token_get_all()` turns it into one
    /// `T_INLINE_HTML`.
    #[test]
    fn halt_compiler_does_not_end_the_scan() {
        let source = b"<?php __halt_compiler(); foo 'x';";
        let highlight = super::super::tokenize_highlight(source).unwrap().tokens;
        let ids: Vec<String> = highlight
            .iter()
            .map(|t| super::super::token_name(t.id).map_or_else(|| (t.id as u8 as char).to_string(), str::to_string))
            .collect();
        assert_eq!(
            ids,
            [
                "T_OPEN_TAG",
                "T_HALT_COMPILER",
                "(",
                ")",
                ";",
                "T_WHITESPACE",
                "T_STRING",
                "T_WHITESPACE",
                "T_CONSTANT_ENCAPSED_STRING",
                ";",
            ]
        );
        let tokens = super::super::tokenize(source, 0).unwrap();
        assert_eq!(super::super::token_name(tokens.last().unwrap().id), Some("T_INLINE_HTML"));
    }

    /// Verifies each token gets the kind `zend_highlight()` gives it: tags, magic constants and
    /// valued tokens are default-coloured, valueless ones keyword-coloured, and whitespace,
    /// comments, strings, inline HTML and heredoc ends keep their own kinds.
    #[test]
    fn tokens_carry_zend_highlight_kinds() {
        let source = b"x<?php /* c */ $a = foo(1.5, __LINE__) . \"s$b\" . <<<E\nh\nE;\n?>";
        let kinds: Vec<(String, i64)> = super::super::tokenize_highlight(source)
            .unwrap()
            .tokens
            .iter()
            .map(|t| {
                let name = super::super::token_name(t.id).map_or_else(|| (t.id as u8 as char).to_string(), str::to_string);
                (name, highlight_kind(t.id))
            })
            .filter(|(_, kind)| *kind != KIND_WHITESPACE)
            .collect();
        let expected: Vec<(&str, i64)> = vec![
            ("T_INLINE_HTML", KIND_HTML),
            ("T_OPEN_TAG", KIND_DEFAULT),
            ("T_COMMENT", KIND_COMMENT),
            ("T_VARIABLE", KIND_DEFAULT),
            ("=", KIND_KEYWORD),
            ("T_STRING", KIND_DEFAULT),
            ("(", KIND_KEYWORD),
            ("T_DNUMBER", KIND_DEFAULT),
            (",", KIND_KEYWORD),
            ("T_LINE", KIND_DEFAULT),
            (")", KIND_KEYWORD),
            (".", KIND_KEYWORD),
            ("\"", KIND_STRING),
            ("T_ENCAPSED_AND_WHITESPACE", KIND_STRING),
            ("T_VARIABLE", KIND_DEFAULT),
            ("\"", KIND_STRING),
            (".", KIND_KEYWORD),
            ("T_START_HEREDOC", KIND_KEYWORD),
            ("T_ENCAPSED_AND_WHITESPACE", KIND_STRING),
            ("T_END_HEREDOC", KIND_END_HEREDOC),
            (";", KIND_KEYWORD),
            ("T_CLOSE_TAG", KIND_DEFAULT),
        ];
        let actual: Vec<(&str, i64)> = kinds.iter().map(|(name, kind)| (name.as_str(), *kind)).collect();
        assert_eq!(actual, expected);
    }

    /// Verifies a lexical warning keeps its message, its PHP severity and the byte position the
    /// runtime uses to raise it before the token that contains it.
    #[test]
    fn warnings_carry_message_severity_and_position() {
        let source = b"<?php $a = \"\\400\";";
        let scan = unsafe { highlight_scan(source.as_ptr(), source.len(), free, std::ptr::null_mut()) };
        let (tokens, warnings) = words(scan);
        assert_eq!(warnings.len(), 1);
        let (pos, severity, message) = &warnings[0];
        assert_eq!(*severity, 2);
        assert_eq!(message.as_slice(), b"Octal escape sequence overflow \\400 is greater than \\377");
        let string = tokens.iter().find(|t| t[1] <= *pos && *pos < t[1] + t[2]).unwrap();
        assert_eq!(super::super::token_name(string[0]), Some("T_CONSTANT_ENCAPSED_STRING"));
        unsafe { highlight_release(scan) };
    }

    /// Verifies a live snapshot stays charged for at least its words, that releasing it gives
    /// every byte back, and that a limit below the scanner's lists refuses the scan with nothing
    /// left charged and the refused size reported: a source of many one-byte tokens cannot
    /// allocate past the host's limit.
    #[test]
    fn the_scan_is_charged_against_the_host_limit() {
        let source = [b"<?php ".as_slice(), &[b';'; 100_000]].concat();
        LIMIT.with(|limit| limit.set(usize::MAX));
        let mut refused = 0usize;
        let scan = unsafe { highlight_scan(source.as_ptr(), source.len(), counted, &mut refused) };
        assert!(!scan.is_null());
        assert_eq!(refused, 0);
        let (tokens, _) = words(scan);
        assert_eq!(tokens.len(), 100_001);
        assert!(LIVE.with(Cell::get) >= tokens.len() * 4 * size_of::<i64>());
        unsafe { highlight_release(scan) };
        assert_eq!(LIVE.with(Cell::get), 0);

        LIMIT.with(|limit| limit.set(1 << 20));
        let scan = unsafe { highlight_scan(source.as_ptr(), source.len(), counted, &mut refused) };
        assert!(scan.is_null());
        assert!(refused >= crate::scanner::CHUNK, "the refused charge is reported: {refused}");
        assert_eq!(LIVE.with(Cell::get), 0);
        LIMIT.with(|limit| limit.set(usize::MAX));
    }

    /// Verifies an empty source scans to no tokens and a null source with a length is refused.
    #[test]
    fn empty_and_null_sources() {
        let scan = unsafe { highlight_scan(std::ptr::null(), 0, free, std::ptr::null_mut()) };
        assert!(!scan.is_null());
        let (tokens, warnings) = words(scan);
        assert!(tokens.is_empty() && warnings.is_empty());
        unsafe { highlight_release(scan) };
        let mut refused = 0usize;
        assert!(unsafe { highlight_scan(std::ptr::null(), 3, free, &mut refused) }.is_null());
        assert_eq!(refused, 0, "a refused source is not a refused charge");
        unsafe { highlight_release(std::ptr::null_mut()) };
    }
}
