//! Purpose:
//! Parses PHP delimited preg patterns and compiles them into PCRE2 regexes.
//!
//! Called from:
//! - `crate::interpreter::builtins::regex` entrypoint modules.
//!
//! Key details:
//! - An invalid pattern warns with PHP's text and makes the builtin return its failure value.
//! - Real PHP modifiers and pattern arrays that eval does not implement stay runtime errors, so
//!   they never look like an invalid pattern.
//! - Space, LF, and CR in the modifier suffix are ignored. `x` is extended mode.

use super::super::super::*;

/// Compiles the pattern of one `preg_*` call, or warns and returns `None` for an invalid one.
///
/// Every call starts from a clean `preg_last_error()`. A pattern PHP refuses raises PHP's
/// `E_WARNING` and records `PREG_INTERNAL_ERROR`; the caller then returns the builtin's failure
/// value. A real PHP modifier this runtime does not map stays an explicit runtime error.
pub(in crate::interpreter) fn eval_preg_compile(
    function: &str,
    pattern: RuntimeCellHandle,
    context: &mut ElephcEvalContext,
    values: &mut impl RuntimeValueOps,
) -> Result<Option<Regex>, EvalStatus> {
    eval_preg_set_last_error(0);
    if matches!(values.type_tag(pattern)?, EVAL_TAG_ARRAY | EVAL_TAG_ASSOC) {
        // `preg_replace()` and friends take pattern lists, which eval does not implement.
        return Err(EvalStatus::UnsupportedConstruct);
    }
    let pattern = values.string_bytes(pattern)?;
    let failure = match eval_preg_compile_pattern(&pattern) {
        Ok(regex) => return Ok(Some(regex)),
        Err(EvalPregPatternError::Unsupported | EvalPregPatternError::NoEngine) => {
            return Err(EvalStatus::RuntimeFatal);
        }
        Err(EvalPregPatternError::Invalid(message)) => message,
    };
    let warned =
        eval_dispatch_php_error(&format!("{function}(): {failure}"), E_WARNING, context, values);
    // Recorded last, as php-src does: a warning handler may run its own `preg_*` call.
    eval_preg_set_last_error(EVAL_PREG_INTERNAL_ERROR);
    warned.map(|_| None)
}

/// Why one delimited pattern cannot run.
#[derive(Debug, PartialEq, Eq)]
pub(in crate::interpreter) enum EvalPregPatternError {
    /// PHP refuses the pattern with this warning text.
    Invalid(String),
    /// A valid pattern that eval cannot run: a modifier it does not implement (`A`, `D`, `J`,
    /// `n`, `r`), or a NUL byte in the body.
    Unsupported,
    /// The program was built without the regex engine, so no pattern can run.
    NoEngine,
}

/// Splits one delimited pattern and compiles its body.
fn eval_preg_compile_pattern(pattern: &[u8]) -> Result<Regex, EvalPregPatternError> {
    let (body, modifiers) = eval_preg_pattern_parts(pattern)?;
    if !crate::regex_provider::regex_provider_available() {
        return Err(EvalPregPatternError::NoEngine);
    }
    if body.contains(&0) {
        return Err(EvalPregPatternError::Unsupported);
    }
    let options = modifiers.pcre2_options();
    Regex::compile(&body, modifiers).map_err(|_| {
        EvalPregPatternError::Invalid(match eval_preg_compile_diagnostic(&body, options) {
            Some((message, offset)) => format!("Compilation failed: {message} at offset {offset}"),
            None => "Internal error".to_string(),
        })
    })
}

/// Splits a PHP delimited regex into body bytes and supported modifiers, wording every
/// refusal the way php-src's `pcre_get_compiled_regex_cache()` does.
pub(in crate::interpreter) fn eval_preg_pattern_parts(
    pattern: &[u8],
) -> Result<(Vec<u8>, EvalPregModifiers), EvalPregPatternError> {
    let invalid = |message: String| Err(EvalPregPatternError::Invalid(message));
    let leading = pattern
        .iter()
        .take_while(|byte| matches!(byte, b' ' | b'\t'..=b'\r'))
        .count();
    let pattern = &pattern[leading..];
    let Some(&delimiter) = pattern.first() else {
        return invalid("Empty regular expression".to_string());
    };
    if delimiter.is_ascii_alphanumeric() || matches!(delimiter, b'\\' | 0) {
        return invalid("Delimiter must not be alphanumeric, backslash, or NUL byte".to_string());
    }
    let closing = eval_preg_closing_delimiter(delimiter);
    let Some(close_index) = eval_preg_find_closing_delimiter(pattern, closing) else {
        let kind = if closing == delimiter { "ending" } else { "ending matching" };
        return invalid(format!("No {kind} delimiter '{}' found", char::from(closing)));
    };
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

/// Finds the unescaped closing regex delimiter, skipping nested pairs of a bracket delimiter.
pub(in crate::interpreter) fn eval_preg_find_closing_delimiter(
    pattern: &[u8],
    closing: u8,
) -> Option<usize> {
    let opening = *pattern.first()?;
    let mut depth = 0_usize;
    let mut escaped = false;
    for (index, byte) in pattern.iter().copied().enumerate().skip(1) {
        if escaped {
            escaped = false;
        } else if byte == b'\\' {
            escaped = true;
        } else if byte == closing {
            if depth == 0 {
                return Some(index);
            }
            depth -= 1;
        } else if byte == opening {
            depth += 1;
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

/// Parses PHP regex modifiers.
///
/// Implemented modifiers build the flag word. Space, LF, CR, and the legacy modifiers `S` and
/// `X` are ignored, matching the compiled path. Valid PHP modifiers this runtime does not map
/// (`A`, `D`, `J`, `n`, and PHP 8.4 `r`) are an explicit error. Any other byte, including the
/// removed `e`, is invalid.
pub(in crate::interpreter) fn eval_preg_modifiers(
    modifiers: &[u8],
) -> Result<EvalPregModifiers, EvalPregPatternError> {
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
            b'S' | b'X' | b' ' | b'\n' | b'\r' => {}
            b'A' | b'D' | b'J' | b'n' | b'r' => unsupported = true,
            0 => {
                return Err(EvalPregPatternError::Invalid(
                    "NUL byte is not a valid modifier".to_string(),
                ));
            }
            other => {
                return Err(EvalPregPatternError::Invalid(format!(
                    "Unknown modifier '{}'",
                    char::from(other)
                )));
            }
        }
    }
    if unsupported {
        return Err(EvalPregPatternError::Unsupported);
    }
    Ok(parsed)
}
