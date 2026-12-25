//! Purpose:
//! Parses PHP delimited preg patterns and compiles them into PCRE2 regexes.
//!
//! Called from:
//! - `crate::interpreter::builtins::regex` entrypoint modules.
//!
//! Key details:
//! - All PCRE modifiers PHP 8 accepts are supported (`i m n s x A D S X U u J`,
//!   plus ignored whitespace); `e` and unknown modifiers fail like php-src.
//! - Pattern failures emit php-src's warning text and yield `None` so callers
//!   can return `false`/`null` exactly where PHP does.

use super::super::super::*;

/// Compiles one eval PCRE-style delimited pattern into a PCRE2 regex.
///
/// On a malformed pattern or compilation failure this emits the php-src warning
/// for `caller` and returns `Ok(None)`; the preg error code is set to
/// `PREG_INTERNAL_ERROR`.
pub(in crate::interpreter) fn eval_preg_regex(
    caller: &str,
    pattern: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<std::rc::Rc<Regex>>, EvalStatus> {
    let pattern = values.string_bytes(pattern)?;
    let (body, modifiers) = match eval_preg_pattern_parts(&pattern) {
        Ok(parts) => parts,
        Err(message) => {
            values.warning(&format!("{caller}(): {message}"))?;
            eval_preg_set_last_error(PREG_CODE_INTERNAL_ERROR);
            return Ok(None);
        }
    };
    match eval_preg_compile_cached(&body, &modifiers) {
        Ok(regex) => Ok(Some(regex)),
        Err(error) => {
            values.warning(&format!(
                "{caller}(): Compilation failed: {} at offset {}",
                error.message, error.offset
            ))?;
            eval_preg_set_last_error(PREG_CODE_INTERNAL_ERROR);
            Ok(None)
        }
    }
}

/// Splits a PHP delimited regex into body bytes and supported modifiers.
///
/// Returns php-src's warning message when the pattern is malformed.
pub(in crate::interpreter) fn eval_preg_pattern_parts(
    pattern: &[u8],
) -> Result<(Vec<u8>, EvalPregModifiers), String> {
    let mut start = 0;
    while start < pattern.len() && pattern[start].is_ascii_whitespace() {
        start += 1;
    }
    if start >= pattern.len() {
        return Err("Empty regular expression".to_string());
    }
    let delimiter = pattern[start];
    if delimiter.is_ascii_alphanumeric() || delimiter == b'\\' || delimiter == 0 {
        return Err("Delimiter must not be alphanumeric, backslash, or NUL".to_string());
    }
    let closing = eval_preg_closing_delimiter(delimiter);
    let close_index = eval_preg_find_closing_delimiter(&pattern[start..], closing).ok_or_else(|| {
        if closing == delimiter {
            format!("No ending delimiter '{}' found", delimiter as char)
        } else {
            format!("No ending matching delimiter '{}' found", closing as char)
        }
    })?;
    let body = eval_preg_unescape_delimiter(
        &pattern[start + 1..start + close_index],
        delimiter,
        closing,
    );
    let modifiers = eval_preg_modifiers(&pattern[start + close_index + 1..])?;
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

/// Finds the closing regex delimiter, honoring nesting for paired delimiters.
///
/// `pattern` starts at the opening delimiter, like php-src's scan from `p`.
pub(in crate::interpreter) fn eval_preg_find_closing_delimiter(
    pattern: &[u8],
    closing: u8,
) -> Option<usize> {
    let opening = pattern.first().copied()?;
    let paired = opening != closing;
    let mut brackets = 1usize;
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
        if paired && byte == closing && brackets <= 1 {
            return Some(index);
        }
        if paired && byte == closing {
            brackets -= 1;
            continue;
        }
        if paired && byte == opening {
            brackets += 1;
            continue;
        }
        if !paired && byte == closing {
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

/// Parses PHP regex modifiers exactly like php-src's modifier loop.
///
/// Returns php-src's warning message for unsupported modifiers.
pub(in crate::interpreter) fn eval_preg_modifiers(
    modifiers: &[u8],
) -> Result<EvalPregModifiers, String> {
    let mut parsed = EvalPregModifiers::default();
    for modifier in modifiers {
        match *modifier {
            b'i' => parsed.case_insensitive = true,
            b'm' => parsed.multi_line = true,
            b'n' => parsed.no_auto_capture = true,
            b's' => parsed.dot_matches_new_line = true,
            b'x' => parsed.extended = true,
            b'A' => parsed.anchored = true,
            b'D' => parsed.dollar_end_only = true,
            b'S' | b'X' => {}
            b'U' => parsed.swap_greed = true,
            b'u' => parsed.unicode = true,
            b'J' => parsed.dup_names = true,
            b'e' => {
                return Err(
                    "The /e modifier is no longer supported, use preg_replace_callback instead"
                        .to_string(),
                )
            }
            b' ' | b'\n' | b'\r' => {}
            0 => return Err("NUL is not a valid modifier".to_string()),
            other => return Err(format!("Unknown modifier '{}'", other as char)),
        }
    }
    Ok(parsed)
}
