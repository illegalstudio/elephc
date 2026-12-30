//! Compile-time `--ini` directive override state, shared by the pipeline, codegen and `ir`.
//! Extracted from the root crate (split step 15) so `elephc-ir` can read the overrides
//! without depending on `codegen_support`.

use std::cell::RefCell;

thread_local! {
    static INI_OVERRIDES: RefCell<Vec<(String, String)>> = const { RefCell::new(Vec::new()) };
}

/// Records this compilation's `--ini` directive overrides.
pub fn set_ini_overrides(overrides: Vec<(String, String)>) {
    INI_OVERRIDES.with(|entries| *entries.borrow_mut() = overrides);
}

/// Returns this compilation's `--ini` directive overrides (empty unless
/// [`set_ini_overrides`] ran for it, which is the no-override default).
pub fn ini_overrides() -> Vec<(String, String)> {
    INI_OVERRIDES.with(|entries| entries.borrow().clone())
}

/// Interprets a PHP INI boolean value with `zend_ini_parse_bool`'s spellings and fallback.
pub fn ini_bool(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    match lower.as_str() {
        "true" | "yes" | "on" => true,
        "false" | "no" | "off" | "none" => false,
        _ => {
            // php-src falls back to `strtol(value, NULL, 10) != 0`: leading
            // whitespace and a sign are accepted, and parsing stops at the
            // first non-digit. An overflowing quantity is still nonzero.
            let trimmed = lower.trim_start();
            let bytes = trimmed.as_bytes();
            let mut index = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
            let digit_start = index;
            while bytes.get(index).is_some_and(u8::is_ascii_digit) {
                index += 1;
            }
            if index == digit_start {
                return false;
            }
            trimmed[..index]
                .parse::<i128>()
                .map_or(true, |quantity| quantity != 0)
        }
    }
}

/// Returns whether a PHP INI value is truthy under the engine's loose boolean spelling.
pub fn ini_truthy(value: &str) -> bool {
    !matches!(value.trim().to_ascii_lowercase().as_str(), "" | "0" | "off" | "false" | "no" | "none")
}

pub fn is_ini_space(byte: u8) -> bool {
    byte == b' ' || (0x09..=0x0d).contains(&byte)
}

pub fn ini_digit_value(byte: u8, radix: u32) -> Option<u32> {
    let value = match byte {
        b'0'..=b'9' => u32::from(byte - b'0'),
        b'a'..=b'z' => u32::from(byte - b'a') + 10,
        b'A'..=b'Z' => u32::from(byte - b'A') + 10,
        _ => return None,
    };
    if value < radix {
        Some(value)
    } else {
        None
    }
}

pub fn ini_scanner_value(raw: &str) -> &str {
    let trimmed = raw.trim();
    const TRUE_ALIASES: [&str; 3] = ["on", "true", "yes"];
    const FALSE_ALIASES: [&str; 5] = ["off", "false", "no", "none", "null"];
    if TRUE_ALIASES
        .iter()
        .any(|alias| trimmed.eq_ignore_ascii_case(alias))
    {
        return "1";
    }
    if FALSE_ALIASES
        .iter()
        .any(|alias| trimmed.eq_ignore_ascii_case(alias))
    {
        return "";
    }
    raw
}

pub fn parse_ini_quantity(raw: &str) -> (i64, Option<String>) {
    let bytes = raw.as_bytes();
    // php-src returns 0 for an empty value before it looks at anything else.
    if bytes.is_empty() {
        return (0, None);
    }
    let mut start = 0;
    while start < bytes.len() && is_ini_space(bytes[start]) {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start && is_ini_space(bytes[end - 1]) {
        end -= 1;
    }
    // All whitespace: `strtoul` consumes nothing and php-src reports 0 WITHOUT a diagnostic
    // (VERIFIED: `-d opcache.max_file_size='  '` stores 0 silently).
    if start == end {
        return (0, None);
    }

    let negative = bytes[start] == b'-';
    let mut cursor = start;
    if bytes[cursor] == b'+' || bytes[cursor] == b'-' {
        cursor += 1;
    }
    let no_digits = |message: &str| {
        (
            0_i64,
            Some(format!(
                "Invalid quantity \"{raw}\": {message}, interpreting as \"0\" for backwards compatibility"
            )),
        )
    };
    // php-src's `if (!ZEND_IS_DIGIT(*str)) goto invalid;` — checked on the character AFTER the
    // sign, which is why `-garbage` reports "no valid leading digits" rather than parsing `-0`.
    if cursor >= end || !bytes[cursor].is_ascii_digit() {
        return no_digits("no valid leading digits");
    }

    // Base detection. A leading `0` selects octal and is itself consumed as the first octal
    // digit, which is what makes `08` stop after the `0` (value 0) and hand `8` to the
    // multiplier check.
    let (radix, mut cursor) = if bytes[cursor] == b'0' && cursor + 1 < end {
        match bytes[cursor + 1] | 0x20 {
            b'x' => (16_u32, cursor + 2),
            b'b' => (2_u32, cursor + 2),
            _ => (8_u32, cursor),
        }
    } else if bytes[cursor] == b'0' {
        (8_u32, cursor)
    } else {
        (10_u32, cursor)
    };
    if cursor >= end {
        return no_digits("no digits after base prefix");
    }
    if ini_digit_value(bytes[cursor], radix).is_none() {
        return no_digits("no valid leading digits");
    }

    let mut magnitude: u128 = 0;
    let mut overflowed = false;
    while cursor < end {
        let Some(digit) = ini_digit_value(bytes[cursor], radix) else {
            break;
        };
        if !overflowed {
            magnitude = magnitude * u128::from(radix) + u128::from(digit);
            if magnitude > u128::from(u64::MAX) {
                overflowed = true;
            }
        }
        cursor += 1;
    }
    // `strtoul` returns ULONG_MAX on ERANGE whatever the sign; otherwise the two's-complement
    // negation of the magnitude, cast straight to `zend_long`.
    let unsigned = if overflowed {
        u64::MAX
    } else if negative {
        (magnitude as u64).wrapping_neg()
    } else {
        magnitude as u64
    };
    let value = unsigned as i64;
    if overflowed || (!negative && magnitude > u128::from(i64::MAX as u64)) {
        return (
            value,
            Some(format!(
                "Invalid quantity \"{raw}\": value is out of range, using overflow result for backwards compatibility"
            )),
        );
    }
    if cursor == end {
        return (value, None);
    }

    // Whitespace between the digits and the suffix is legal; `suffix_start` is where php-src's
    // `digits_end` lands after skipping it, and it is the slice point both diagnostics use.
    let mut suffix_start = cursor;
    while suffix_start < end && is_ini_space(bytes[suffix_start]) {
        suffix_start += 1;
    }
    let prefix = String::from_utf8_lossy(&bytes[..suffix_start]).into_owned();
    let last = bytes[end - 1];
    let factor: i64 = match last {
        b'g' | b'G' => 1024 * 1024 * 1024,
        b'm' | b'M' => 1024 * 1024,
        b'k' | b'K' => 1024,
        _ => {
            return (
                value,
                Some(format!(
                    "Invalid quantity \"{raw}\": unknown multiplier \"{}\", interpreting as \"{prefix}\" for backwards compatibility",
                    char::from(last)
                )),
            );
        }
    };
    let scaled = value.wrapping_mul(factor);
    if suffix_start < end - 1 {
        return (
            scaled,
            Some(format!(
                "Invalid quantity \"{raw}\", interpreting as \"{prefix}{}\" for backwards compatibility",
                char::from(last)
            )),
        );
    }
    (scaled, None)
}
