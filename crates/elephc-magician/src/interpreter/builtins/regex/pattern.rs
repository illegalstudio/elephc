//! Purpose:
//! Parses PHP delimited preg patterns and compiles them into PCRE2 regexes.
//!
//! Called from:
//! - `crate::interpreter::builtins::regex` entrypoint modules.
//!
//! Key details:
//! - Only eval-supported modifiers are accepted. Other preg builtins report
//!   malformed patterns as a runtime fatal. `preg_replace_callback()` and `preg_grep()`
//!   separate invalid patterns, which return null or false, from valid modifiers they do
//!   not map.
//!   Space, LF, and CR in the modifier suffix are ignored. `x` is extended mode.

use super::super::super::*;

/// Compiles one eval PCRE-style delimited pattern into a PCRE2 regex.
pub(in crate::interpreter) fn eval_preg_regex(
    pattern: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Regex, EvalStatus> {
    // Every eval `preg_*` call starts from a clean `preg_last_error()`; a malformed or
    // unsupported pattern is a runtime fatal here, so it records no error code.
    eval_preg_set_last_error(0);
    let pattern = values.string_bytes(pattern)?;
    let (body, modifiers) = eval_preg_pattern_parts(&pattern)?;
    Regex::compile(&body, modifiers)
}

/// Compiles one pattern, mapping a compile failure to PHP's `false`-with-`PREG_INTERNAL_ERROR`
/// outcome instead of propagating a runtime fatal.
pub(in crate::interpreter) fn eval_preg_regex_or_false(
    pattern: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<Regex>, EvalStatus> {
    match eval_preg_regex(pattern, values) {
        Ok(regex) => Ok(Some(regex)),
        Err(status) => {
            eval_preg_set_last_error(EVAL_PREG_INTERNAL_ERROR);
            let _ = status;
            Ok(None)
        }
    }
}

/// Splits a PHP delimited regex into body bytes and supported modifiers.
pub(in crate::interpreter) fn eval_preg_pattern_parts(
    pattern: &[u8],
) -> Result<(Vec<u8>, EvalPregModifiers), EvalStatus> {
    if pattern.len() < 2 || pattern[0].is_ascii_alphanumeric() || pattern[0].is_ascii_whitespace() {
        return Err(EvalStatus::RuntimeFatal);
    }
    let delimiter = pattern[0];
    if delimiter == b'\\' {
        return Err(EvalStatus::RuntimeFatal);
    }
    let closing = eval_preg_closing_delimiter(delimiter);
    let close_index =
        eval_preg_find_closing_delimiter(pattern, closing).ok_or(EvalStatus::RuntimeFatal)?;
    let body = eval_preg_unescape_delimiter(&pattern[1..close_index], delimiter, closing);
    let modifiers = eval_preg_modifiers(&pattern[close_index + 1..])?;
    Ok((body, modifiers))
}

/// Returns the closing regex delimiter for PHP's paired delimiter forms.
pub(in crate::interpreter) fn eval_preg_closing_delimiter(delimiter: u8) -> u8 {
    match delimiter {
        b'(' => b')',
        b'[' => b']',
        b'{' => b'}',
        b'<' => b'>',
        _ => delimiter,
    }
}

/// Finds the first unescaped closing regex delimiter.
pub(in crate::interpreter) fn eval_preg_find_closing_delimiter(
    pattern: &[u8],
    closing: u8,
) -> Option<usize> {
    let mut escaped = false;
    for (index, byte) in pattern.iter().copied().enumerate().skip(1) {
        if escaped {
            escaped = false;
            continue;
        }
        if byte == b'\\' {
            escaped = true;
            continue;
        }
        if byte == closing {
            return Some(index);
        }
    }
    None
}

/// Removes escapes that only protect the PHP regex delimiter from pattern stripping.
pub(in crate::interpreter) fn eval_preg_unescape_delimiter(
    body: &[u8],
    delimiter: u8,
    closing: u8,
) -> Vec<u8> {
    let mut result = Vec::with_capacity(body.len());
    let mut index = 0;
    while index < body.len() {
        if body[index] == b'\\'
            && index + 1 < body.len()
            && matches!(body[index + 1], byte if byte == delimiter || byte == closing)
        {
            result.push(body[index + 1]);
            index += 2;
        } else {
            result.push(body[index]);
            index += 1;
        }
    }
    result
}

/// Distinguishes an invalid callback pattern from a modifier this runtime does not map.
pub(in crate::interpreter) enum EvalPregCallbackPattern {
    /// The pattern compiled and can be executed.
    Compiled(Regex),
    /// PHP rejects the pattern and `preg_replace_callback()` returns null.
    Invalid,
    /// A real PHP modifier (`A`, `D`, `S`, `X`, `J`, `n`) that eval does not implement.
    UnsupportedModifier,
}

/// Compiles one callback pattern, keeping unmapped modifiers distinct from invalid patterns.
///
/// Unknown modifiers, a missing delimiter, and a PCRE compile failure are
/// `Invalid`. A modifier PHP accepts but this runtime does not implement is
/// `UnsupportedModifier`, which the caller reports as the previous explicit error.
pub(in crate::interpreter) fn eval_preg_callback_pattern(
    pattern: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<EvalPregCallbackPattern, EvalStatus> {
    eval_preg_set_last_error(0);
    let pattern = values.string_bytes(pattern)?;
    let compiled = compile_preg_callback_pattern(&pattern);
    // Only an invalid pattern is PHP's internal error; an unsupported modifier is the
    // caller's explicit runtime error and records nothing.
    if matches!(compiled, EvalPregCallbackPattern::Invalid) {
        eval_preg_set_last_error(EVAL_PREG_INTERNAL_ERROR);
    }
    Ok(compiled)
}

/// Classifies one pattern's delimiters and modifiers, then compiles a fully supported pattern.
fn compile_preg_callback_pattern(pattern: &[u8]) -> EvalPregCallbackPattern {
    let (body, modifiers) = match eval_preg_callback_pattern_parts(pattern) {
        Ok(parts) => parts,
        Err(failure) => return failure,
    };
    match Regex::compile(&body, modifiers) {
        Ok(regex) => EvalPregCallbackPattern::Compiled(regex),
        Err(_) => EvalPregCallbackPattern::Invalid,
    }
}

/// Splits a callback pattern, or reports why it cannot be compiled here.
fn eval_preg_callback_pattern_parts(
    pattern: &[u8],
) -> Result<(Vec<u8>, EvalPregModifiers), EvalPregCallbackPattern> {
    if pattern.len() < 2
        || pattern[0].is_ascii_alphanumeric()
        || pattern[0].is_ascii_whitespace()
        || pattern[0] == b'\\'
    {
        return Err(EvalPregCallbackPattern::Invalid);
    }
    let delimiter = pattern[0];
    let closing = eval_preg_closing_delimiter(delimiter);
    let Some(close_index) = eval_preg_find_closing_delimiter(pattern, closing) else {
        return Err(EvalPregCallbackPattern::Invalid);
    };
    let body = eval_preg_unescape_delimiter(&pattern[1..close_index], delimiter, closing);
    let modifiers = eval_preg_callback_modifiers(&pattern[close_index + 1..])?;
    Ok((body, modifiers))
}

/// Parses callback modifiers.
///
/// Implemented modifiers build the flag word. Space, LF, CR, and the legacy
/// modifiers `S` and `X` are ignored, matching the compiled path. Valid PHP
/// modifiers this runtime does not map (`A`, `D`, and PHP 8.4 `n`) are an
/// explicit error. Any other byte, including the removed `e`, is invalid.
fn eval_preg_callback_modifiers(
    modifiers: &[u8],
) -> Result<EvalPregModifiers, EvalPregCallbackPattern> {
    let mut parsed = EvalPregModifiers::default();
    let mut unsupported = false;
    for modifier in modifiers {
        match *modifier {
            b'i' => parsed.case_insensitive = true,
            b'm' => parsed.multi_line = true,
            b's' => parsed.dot_matches_new_line = true,
            b'U' => parsed.swap_greed = true,
            b'u' => parsed.unicode = true,
            b'x' => parsed.extended = true,
            b'J' => parsed.dup_names = true,
            b'r' => parsed.caseless_restrict = true,
            b'S' | b'X' | b' ' | b'\n' | b'\r' => {}
            b'A' | b'D' | b'n' => unsupported = true,
            _ => return Err(EvalPregCallbackPattern::Invalid),
        }
    }
    if unsupported {
        return Err(EvalPregCallbackPattern::UnsupportedModifier);
    }
    Ok(parsed)
}

/// Parses eval-supported PHP regex modifiers.
///
/// Space, LF, CR, and the legacy modifiers `S` and `X` are ignored. `x`
/// requests extended mode. Any other byte, including a valid modifier this
/// runtime does not map, is a runtime fatal.
pub(in crate::interpreter) fn eval_preg_modifiers(
    modifiers: &[u8],
) -> Result<EvalPregModifiers, EvalStatus> {
    let mut parsed = EvalPregModifiers::default();
    for modifier in modifiers {
        match *modifier {
            b'i' => parsed.case_insensitive = true,
            b'm' => parsed.multi_line = true,
            b's' => parsed.dot_matches_new_line = true,
            b'U' => parsed.swap_greed = true,
            b'u' => parsed.unicode = true,
            b'x' => parsed.extended = true,
            b'J' => parsed.dup_names = true,
            b'r' => parsed.caseless_restrict = true,
            b'S' | b'X' | b' ' | b'\n' | b'\r' => {}
            _ => return Err(EvalStatus::RuntimeFatal),
        }
    }
    Ok(parsed)
}

/// Scans a delimiter-stripped pattern body for named capture groups and `(*MARK:)` verbs.
///
/// PCRE2 numbers capturing groups by opening-parenthesis order, so a byte scan that skips
/// escapes, character classes, `\Q...\E` quoting, comments, and non-capturing constructs
/// yields the same `(name, capture index)` pairs as the engine's name table. In extended mode
/// unescaped whitespace and `#` comments are ignored, like the compiler.
pub(in crate::interpreter) fn eval_preg_pattern_names(
    body: &[u8],
    extended: bool,
) -> (Vec<(Vec<u8>, usize)>, Vec<Vec<u8>>) {
    let mut names = Vec::new();
    let mut marks = Vec::new();
    let mut group = 0_usize;
    let mut index = 0_usize;
    let mut in_class = false;
    let mut in_quote = false;
    while index < body.len() {
        let byte = body[index];
        if in_quote {
            if byte == b'\\' && body.get(index + 1) == Some(&b'E') {
                in_quote = false;
                index += 2;
            } else {
                index += 1;
            }
            continue;
        }
        if in_class {
            if byte == b'\\' {
                index += 2;
            } else {
                if byte == b']' {
                    in_class = false;
                }
                index += 1;
            }
            continue;
        }
        match byte {
            b'\\' => {
                if body.get(index + 1) == Some(&b'Q') {
                    in_quote = true;
                    index += 2;
                } else {
                    index += 2;
                }
            }
            b'[' => {
                in_class = true;
                index += 1;
            }
            b'#' if extended => {
                while index < body.len() && body[index] != b'\n' {
                    index += 1;
                }
            }
            _ if extended && byte.is_ascii_whitespace() => index += 1,
            b'(' => {
                index = scan_paren(body, index, &mut group, &mut names, &mut marks);
            }
            _ => index += 1,
        }
    }
    (names, marks)
}

/// Handles one `(` construct, returning the index just past it.
fn scan_paren(
    body: &[u8],
    start: usize,
    group: &mut usize,
    names: &mut Vec<(Vec<u8>, usize)>,
    marks: &mut Vec<Vec<u8>>,
) -> usize {
    if body[start..].starts_with(b"(?#") {
        let mut index = start + 3;
        while index < body.len() && body[index] != b')' {
            index += 1;
        }
        return (index + 1).min(body.len());
    }
    if body[start..].starts_with(b"(*MARK:") {
        let name_start = start + 7;
        let mut index = name_start;
        while index < body.len() && body[index] != b')' {
            index += 1;
        }
        marks.push(body[name_start..index].to_vec());
        return (index + 1).min(body.len());
    }
    if body.get(start + 1) == Some(&b'*') {
        // Other verbs (*SKIP, *FAIL, ...): no group, skip past the closing paren.
        let mut index = start + 2;
        while index < body.len() && body[index] != b')' {
            index += 1;
        }
        return (index + 1).min(body.len());
    }
    if body.get(start + 1) != Some(&b'?') {
        *group += 1;
        return start + 1;
    }
    match body.get(start + 2) {
        Some(b'P') => match body.get(start + 3) {
            Some(b'<') => {
                *group += 1;
                push_named(body, start + 4, b'>', *group, names)
            }
            // (?P=name) backreference and (?P>name) subroutine capture nothing.
            _ => start + 3,
        },
        Some(b'<') => match body.get(start + 3) {
            Some(b'=') | Some(b'!') => start + 4,
            _ => {
                *group += 1;
                push_named(body, start + 3, b'>', *group, names)
            }
        },
        Some(b'\'') => {
            *group += 1;
            push_named(body, start + 3, b'\'', *group, names)
        }
        // (?: (?= (?! (?<= (?<! (?| (?flags) (?flags: (?C ... capture nothing.
        _ => start + 2,
    }
}

/// Records one named capturing group, returning the index past the name terminator.
fn push_named(
    body: &[u8],
    name_start: usize,
    terminator: u8,
    group: usize,
    names: &mut Vec<(Vec<u8>, usize)>,
) -> usize {
    let mut index = name_start;
    while index < body.len() && body[index] != terminator {
        index += 1;
    }
    names.push((body[name_start..index].to_vec(), group));
    (index + 1).min(body.len())
}
