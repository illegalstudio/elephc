//! Purpose:
//! Declarative eval registry entry for `htmlspecialchars`.
//!
//! Called from:
//! - `crate::interpreter::builtins::string`.
//!
//! Key details:
//! - Runtime dispatch is declared here and implemented through the HTML entity hook.
//! - `$flags` selects the escaped quotes and the single-quote entity exactly like the compiled
//!   `__rt_htmlspecialchars` helper (#1464), and `$double_encode` which entities are kept;
//!   `$encoding` is evaluated and not applied, as there.

eval_builtin! {
    contract: "htmlspecialchars",
    area: String,
    direct: HtmlEntity,
    values: HtmlEntity,
}

use super::super::super::*;
use elephc_builtin_contract::html_entities;

/// Evaluates PHP `htmlspecialchars(...)` over one eval string expression.
pub(in crate::interpreter) fn eval_builtin_htmlspecialchars(
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    super::htmlspecialchars::eval_builtin_html_entity_named("htmlspecialchars", args, context, scope, values)
}

/// PHP's `ENT_HTML_QUOTE_SINGLE` bit: escape `'`.
const ENT_HTML_QUOTE_SINGLE: i64 = 1;
/// PHP's `ENT_COMPAT` bit: escape `"`.
const ENT_COMPAT: i64 = 2;
/// PHP's `ENT_DISALLOWED` bit: a kept numeric entity must be a character of the document type.
const ENT_DISALLOWED: i64 = 128;
/// PHP's default `$flags`: `ENT_QUOTES | ENT_SUBSTITUTE | ENT_HTML401`.
pub(in crate::interpreter) const ENT_DEFAULT_FLAGS: i64 = 11;

/// Evaluates a named HTML entity encode/decode builtin over one string expression.
///
/// The encoders accept optional `$flags`, `$encoding` and `$double_encode` arguments. Every
/// argument is evaluated in source order; `$encoding` has no effect, as in the compiled helper.
pub(in crate::interpreter) fn eval_builtin_html_entity_named(
    name: &str,
    args: &[EvalExpr],
    context: &mut ElephcEvalContext,
    scope: &mut ElephcEvalScope,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let mut evaluated = Vec::with_capacity(args.len());
    for arg in args {
        evaluated.push(eval_expr(arg, context, scope, values)?);
    }
    eval_html_entity_values(name, &evaluated, values)
}

/// Applies a named HTML entity builtin to its evaluated arguments, filling PHP's defaults.
///
/// `html_entity_decode()` takes only the string here.
pub(in crate::interpreter) fn eval_html_entity_values(
    name: &str,
    args: &[RuntimeCellHandle],
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let most = if matches!(name, "htmlspecialchars" | "htmlentities") { 4 } else { 1 };
    let Some(value) = args.first().copied().filter(|_| args.len() <= most) else {
        return Err(EvalStatus::RuntimeFatal);
    };
    let flags = match args.get(1) {
        Some(flags) => eval_int_value(*flags, values)?,
        None => ENT_DEFAULT_FLAGS,
    };
    let double_encode = match args.get(3) {
        Some(double_encode) => values.truthy(*double_encode)?,
        None => true,
    };
    eval_html_entity_named_result(name, value, flags, double_encode, values)
}

/// Applies the eval-supported HTML entity transform for one PHP string value.
///
/// `flags` and `double_encode` only affect the encoders; `html_entity_decode()` ignores them.
pub(in crate::interpreter) fn eval_html_entity_named_result(
    name: &str,
    value: RuntimeCellHandle,
    flags: i64,
    double_encode: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    match name {
        "htmlspecialchars" => eval_htmlspecialchars_result(value, flags, double_encode, values),
        "htmlentities" => eval_htmlentities_result(value, flags, double_encode, values),
        "html_entity_decode" => eval_html_entity_decode_result(value, values),
        _ => Err(EvalStatus::UnsupportedConstruct),
    }
}

/// Encodes the HTML-special byte characters the compiled helper encodes, under `$flags`.
///
/// `"` is escaped only under `ENT_COMPAT` and `'` only under `ENT_HTML_QUOTE_SINGLE`, so
/// `ENT_NOQUOTES` leaves both literal; the single quote is `&#039;` under HTML 4.01 and `&apos;`
/// under the XML1, XHTML and HTML5 doctypes. Without `double_encode`, an `&` that starts an
/// entity is copied with it.
pub(in crate::interpreter) fn eval_htmlspecialchars_result(
    value: RuntimeCellHandle,
    flags: i64,
    double_encode: bool,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let bytes = values.string_bytes(value)?;
    let single_quote: &[u8] =
        if flags & html_entities::DOCTYPE_MASK == html_entities::DOCTYPE_HTML401 { b"&#039;" } else { b"&apos;" };
    let mut output = Vec::with_capacity(bytes.len());
    let mut rest = bytes.as_slice();
    while let [byte, after @ ..] = rest {
        rest = after;
        match byte {
            b'&' => match (!double_encode).then(|| html_entity_length(after, flags)).flatten() {
                Some(length) => {
                    output.push(b'&');
                    output.extend_from_slice(&after[..length]);
                    rest = &after[length..];
                }
                None => output.extend_from_slice(b"&amp;"),
            },
            b'<' => output.extend_from_slice(b"&lt;"),
            b'>' => output.extend_from_slice(b"&gt;"),
            b'"' if flags & ENT_COMPAT != 0 => output.extend_from_slice(b"&quot;"),
            b'\'' if flags & ENT_HTML_QUOTE_SINGLE != 0 => output.extend_from_slice(single_quote),
            _ => output.push(*byte),
        }
    }
    values.string_bytes_value(&output)
}

/// Returns the length of the entity `text` starts with, after its `&` and with its `;`.
///
/// The rules are those of the compiled `__rt_html_entity_length`: a number up to U+10FFFF, or
/// a name of the document type in `flags`.
fn html_entity_length(text: &[u8], flags: i64) -> Option<usize> {
    let end = text.iter().position(|byte| *byte == b';')?;
    let body = &text[..end];
    let known = match body.strip_prefix(b"#") {
        Some(number) => entity_code_point(number).is_some_and(|code| {
            flags & ENT_DISALLOWED == 0 || document_allows(code, flags)
        }),
        None => html_entities::is_entity_name(flags, body),
    };
    known.then_some(end + 1)
}

/// Reads the digits of a numeric entity, with C `strtol`'s second `0x` after an `x`.
fn entity_code_point(number: &[u8]) -> Option<u32> {
    let (digits, base) = match number {
        [b'x' | b'X', b'0', b'x' | b'X', digits @ ..] | [b'x' | b'X', digits @ ..] => (digits, 16),
        digits => (digits, 10),
    };
    if digits.is_empty() {
        return None;
    }
    digits.iter().try_fold(0u32, |code, digit| {
        let code = code * base + char::from(*digit).to_digit(base)?;
        (code <= 0x10FFFF).then_some(code)
    })
}

/// Returns whether the document type in `flags` allows a numeric entity for `code`.
fn document_allows(code: u32, flags: i64) -> bool {
    match flags & html_entities::DOCTYPE_MASK {
        html_entities::DOCTYPE_HTML401 => true,
        html_entities::DOCTYPE_XML1 | html_entities::DOCTYPE_XHTML => {
            matches!(code, 0x09 | 0x0A | 0x0D | 0x20..=0xD7FF | 0xE000..=0xFFFD | 0x10000..)
        }
        _ => {
            matches!(code, 0x09 | 0x0A | 0x0C | 0x20..=0x7E | 0xA0..)
                && code & 0xFFFF < 0xFFFE
                && !matches!(code, 0xFDD0..=0xFDEF)
        }
    }
}

/// Decodes one pass of the HTML entities emitted by the eval/static encoders.
pub(in crate::interpreter) fn eval_html_entity_decode_value_result(
    value: RuntimeCellHandle,
    values: &mut impl RuntimeValueOps,
) -> Result<RuntimeCellHandle, EvalStatus> {
    let bytes = values.string_bytes(value)?;
    let mut output = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'&' {
            if let Some((decoded, width)) = eval_html_entity_at(&bytes[index..]) {
                output.push(decoded);
                index += width;
                continue;
            }
        }
        output.push(bytes[index]);
        index += 1;
    }
    values.string_bytes_value(&output)
}

/// Returns the decoded byte and consumed width for one supported HTML entity.
pub(in crate::interpreter) fn eval_html_entity_at(bytes: &[u8]) -> Option<(u8, usize)> {
    for (entity, decoded) in [
        (b"&lt;".as_slice(), b'<'),
        (b"&gt;".as_slice(), b'>'),
        (b"&quot;".as_slice(), b'"'),
        (b"&#039;".as_slice(), b'\''),
        (b"&#39;".as_slice(), b'\''),
        (b"&amp;".as_slice(), b'&'),
    ] {
        if bytes.starts_with(entity) {
            return Some((decoded, entity.len()));
        }
    }
    None
}
