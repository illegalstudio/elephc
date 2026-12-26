//! Purpose:
//! The request-input rules of a `--web` request that php applies before any array exists:
//! the `max_input_vars` bound, the `Cookie` header's own syntax, and the url-encoded queries
//! the prelude hands to the `parse_str` engine for `$_COOKIE` and the `$_POST` form fields.
//!
//! Called from:
//! - `crate::request_state` (`elephc_web_multipart_query`) and the compiled web prelude,
//!   through the C-ABI getters below.
//! - `crate::uploads` (the multipart part bound follows `max_input_vars`).
//!
//! Key details:
//! - The array shapes (`a[b]`, `c[]`, name mangling, the nesting limit) are never decided
//!   here: the prelude feeds `$_GET`, `$_POST` and `$_COOKIE` through `__elephc_parse_str`,
//!   the engine behind `parse_str()`. This module only turns what is not a plain query into
//!   one the engine reads back to the same bytes, by percent-encoding every byte that is not
//!   an ASCII letter or digit.
//! - `$_COOKIE` is not a plain query, so it is converted here: fields split on `;` only,
//!   leading white space dropped, the name taken verbatim (no `+` / `%XX` decoding), the
//!   value `rawurldecode`d (no `+` decoding, not trimmed), and a cookie without brackets is
//!   ignored when that name is already registered, as php's first-wins cookie rule works.
//!   At most `max_input_vars` fields are read; the next one logs php's warning and ends the
//!   scan, so a header of thousands of cookies costs a fixed amount.
//! - `max_input_vars` comes from php's ini (`--ini max_input_vars=N`, default 1000): the
//!   prelude passes its raw value in at the start of every request.

use std::collections::HashSet;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::sync::atomic::{AtomicUsize, Ordering};

/// php's default `max_input_vars`.
pub(crate) const DEFAULT_MAX_INPUT_VARS: usize = 1000;

/// The `max_input_vars` of the current request, as the prelude read it from the ini.
static MAX_INPUT_VARS: AtomicUsize = AtomicUsize::new(DEFAULT_MAX_INPUT_VARS);

/// Returns the `max_input_vars` limit in force for the current request.
pub(crate) fn max_input_vars() -> usize {
    MAX_INPUT_VARS.load(Ordering::Relaxed)
}

/// Parses an ini quantity the way php's `zend_atol` does: an integer in base 10, 8 (`0` prefix)
/// or 16 (`0x` prefix), then one optional `K`, `M` or `G` multiplier. A negative value means
/// "unlimited"; text that is no number gives `None`.
pub(crate) fn parse_ini_quantity(raw: &str) -> Option<i64> {
    let text = raw.trim();
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text.strip_prefix('+').unwrap_or(text)),
    };
    let (radix, digits) = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        (16, hex)
    } else if text.len() > 1 && text.starts_with('0') && text.as_bytes()[1].is_ascii_digit() {
        (8, &text[1..])
    } else {
        (10, text)
    };
    let end = digits.find(|c: char| !c.is_digit(radix)).unwrap_or(digits.len());
    let base = i64::from_str_radix(&digits[..end], radix).ok()?;
    let factor: i64 = match digits[end..].chars().next() {
        Some('k' | 'K') => 1 << 10,
        Some('m' | 'M') => 1 << 20,
        Some('g' | 'G') => 1 << 30,
        _ => 1,
    };
    let value = base.saturating_mul(factor);
    Some(if negative { -value } else { value })
}

/// Records the request's `max_input_vars` from the ini's raw text: a negative value removes the
/// bound, an unreadable one keeps php's default.
pub(crate) fn set_max_input_vars(raw: &str) {
    let limit = match parse_ini_quantity(raw) {
        Some(value) if value < 0 => usize::MAX,
        Some(value) => usize::try_from(value).unwrap_or(usize::MAX),
        None => DEFAULT_MAX_INPUT_VARS,
    };
    MAX_INPUT_VARS.store(limit, Ordering::Relaxed);
}

/// php's default `max_input_nesting_level`.
pub(crate) const DEFAULT_MAX_NESTING: i64 = 64;

/// The `max_input_nesting_level` of the current request, as the prelude read it from the ini.
static MAX_NESTING: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(DEFAULT_MAX_NESTING);

/// Returns the `max_input_nesting_level` in force for the current request.
pub(crate) fn max_nesting() -> i64 {
    MAX_NESTING.load(Ordering::Relaxed)
}

/// Records the request's `max_input_nesting_level` from the ini's raw text; a negative or
/// unreadable value keeps php's default (the engine refuses negative values the same way).
pub(crate) fn set_max_nesting(raw: &str) {
    let level = match parse_ini_quantity(raw) {
        Some(value) if value >= 0 => value,
        _ => DEFAULT_MAX_NESTING,
    };
    MAX_NESTING.store(level, Ordering::Relaxed);
}

/// Appends `bytes` to `out`, percent-encoding everything but ASCII letters and digits, so the
/// `parse_str` engine's url decoding gives back exactly `bytes` (including `+`, `%` and NUL).
pub(crate) fn encode_component(bytes: &[u8], out: &mut Vec<u8>) {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    out.reserve(bytes.len());
    for &byte in bytes {
        if byte.is_ascii_alphanumeric() {
            out.push(byte);
        } else {
            out.extend_from_slice(&[b'%', HEX[usize::from(byte >> 4)], HEX[usize::from(byte & 15)]]);
        }
    }
}

/// Appends one `name=value` field, both sides encoded by [`encode_component`], to a query.
pub(crate) fn push_field(query: &mut Vec<u8>, name: &[u8], value: &[u8]) {
    if !query.is_empty() {
        query.push(b'&');
    }
    encode_component(name, query);
    query.push(b'=');
    encode_component(value, query);
}

/// `rawurldecode`: valid `%XX` escapes only, `+` stays a plus, malformed escapes stay as is.
fn raw_url_decode(bytes: &[u8]) -> Vec<u8> {
    let hex = |byte: u8| char::from(byte).to_digit(16);
    let mut out = Vec::with_capacity(bytes.len());
    let mut at = 0;
    while at < bytes.len() {
        if bytes[at] == b'%' && at + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex(bytes[at + 1]), hex(bytes[at + 2])) {
                out.push((high * 16 + low) as u8);
                at += 3;
                continue;
            }
        }
        out.push(bytes[at]);
        at += 1;
    }
    out
}

/// `urldecode`: valid `%XX` escapes, and `+` for a space.
pub(crate) fn url_decode(bytes: &[u8]) -> Vec<u8> {
    let spaced: Vec<u8> = bytes.iter().map(|&byte| if byte == b'+' { b' ' } else { byte }).collect();
    raw_url_decode(&spaced)
}

/// What registering a cookie name does at the top level of `$_COOKIE`, as the `parse_str`
/// engine's name rules define it: the key it writes or the root it descends into, and whether
/// it writes a plain value there (no usable bracket pair) rather than opening an array.
struct CookieRoot {
    /// The mangled top-level key.
    key: Vec<u8>,
    /// True when the cookie stores a plain value directly under `key`.
    leaf: bool,
}

/// Returns the top-level effect of registering `name`, or `None` when php registers nothing
/// (an empty name or one starting with `[`).
fn cookie_root(name: &[u8]) -> Option<CookieRoot> {
    let name = &name[..name.iter().position(|&b| b == 0).unwrap_or(name.len())];
    let name = &name[name.iter().take_while(|&&b| b == b' ').count()..];
    let bracket = name.iter().position(|&b| b == b'[');
    let root_end = bracket.unwrap_or(name.len());
    if root_end == 0 {
        return None;
    }
    let mangle = |bytes: &[u8], brackets: bool| -> Vec<u8> {
        bytes
            .iter()
            .map(|&b| if matches!(b, b' ' | b'.') || (brackets && b == b'[') { b'_' } else { b })
            .collect()
    };
    let Some(open) = bracket else {
        return Some(CookieRoot { key: mangle(name, false), leaf: true });
    };
    let start = open + 1;
    let probe = start + usize::from(name.get(start).is_some_and(|b| matches!(b, b' ' | b'\t'..=b'\r')));
    let closed = name.get(probe..).is_some_and(|rest| rest.contains(&b']'));
    if closed {
        Some(CookieRoot { key: mangle(&name[..root_end], false), leaf: false })
    } else {
        Some(CookieRoot { key: mangle(name, true), leaf: true })
    }
}

/// The url-encoded query for one `Cookie` header, and whether the header held more than
/// `max_vars` cookies (the scan stopped there).
pub(crate) fn cookie_query(header: &[u8], max_vars: usize) -> (Vec<u8>, bool) {
    let mut query = Vec::new();
    let mut seen: HashSet<Vec<u8>> = HashSet::new();
    let mut count = 0usize;
    for segment in header.split(|&b| b == b';') {
        let segment = &segment[segment.iter().take_while(|b| b.is_ascii_whitespace() || **b == 0x0b).count()..];
        if segment.is_empty() {
            continue;
        }
        count += 1;
        if count > max_vars {
            return (query, true);
        }
        let (name, value) = match segment.iter().position(|&b| b == b'=') {
            Some(at) => (&segment[..at], &segment[at + 1..]),
            None => (segment, &b""[..]),
        };
        let Some(root) = cookie_root(name) else { continue };
        if root.leaf && seen.contains(&root.key) {
            continue;
        }
        seen.insert(root.key);
        push_field(&mut query, name, &raw_url_decode(value));
    }
    (query, false)
}

/// php's startup warning for an exceeded `max_input_vars`, as logged for a request.
pub(crate) fn exceeded_message(limit: &dyn std::fmt::Display) -> String {
    format!(
        "Input variables exceeded {limit}. To increase the limit change max_input_vars in php.ini."
    )
}

/// Logs one php startup warning to stderr, the way php's error log shows it for a request.
pub(crate) fn log_startup_warning(message: &str) {
    eprintln!("PHP Warning:  PHP Request Startup: {message} in Unknown on line 0");
}

/// Reads a C string argument as text, empty when null.
unsafe fn text(ptr: *const c_char) -> String {
    if ptr.is_null() {
        return String::new();
    }
    CStr::from_ptr(ptr).to_string_lossy().into_owned()
}

/// Holds the last cookie query so the pointer handed to the prelude stays valid until the
/// next call. Handlers run one at a time in their process.
static mut COOKIE_QUERY: Option<CString> = None;

/// Records the request's `max_input_vars` from the ini's raw text. The prelude calls it first
/// thing for every request, before any input is read.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_input_limits(raw_max_vars: *const c_char) {
    set_max_input_vars(&text(raw_max_vars));
}

/// Records the request's `max_input_nesting_level` from the ini's raw text, for the `$_FILES`
/// registration. The prelude calls it right after [`elephc_web_input_limits`].
#[no_mangle]
pub unsafe extern "C" fn elephc_web_input_nesting(raw_nesting: *const c_char) {
    set_max_nesting(&text(raw_nesting));
}

/// Converts the `Cookie` header into the url-encoded query that `__elephc_parse_str` turns
/// into `$_COOKIE`, logging php's warning when the header holds more than `max_input_vars`
/// cookies. Valid until the next call.
#[no_mangle]
pub unsafe extern "C" fn elephc_web_cookie_query(header: *const c_char) -> *const c_char {
    let header = if header.is_null() { &[][..] } else { CStr::from_ptr(header).to_bytes() };
    let limit = max_input_vars();
    let (query, exceeded) = cookie_query(header, limit);
    if exceeded {
        log_startup_warning(&exceeded_message(&limit));
    }
    // The query holds only `%XX` escapes and ASCII alphanumerics, `=` and `&`: no NUL byte.
    let stored = replace_slot(&mut *core::ptr::addr_of_mut!(COOKIE_QUERY), CString::new(query).unwrap_or_default());
    stored.as_ptr()
}

/// Stores `value` in `slot`, dropping the value it replaces, and returns a reference to the
/// new one. A raw `ptr::write` over an occupied slot would leak the previous value.
fn replace_slot<T>(slot: &mut Option<T>, value: T) -> &T {
    slot.insert(value)
}

/// Logs the startup warning for an exceeded `max_input_vars` the `parse_str` engine reported:
/// `limit_plus_one` is the engine's encoding (the limit plus one), `0` meaning no excess.
#[no_mangle]
pub extern "C" fn elephc_web_input_exceeded(limit_plus_one: i64) {
    if limit_plus_one > 0 {
        log_startup_warning(&exceeded_message(&(limit_plus_one - 1)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Decodes the `%XX` escapes of a generated query back to text, for readable assertions.
    fn show(query: &[u8]) -> String {
        String::from_utf8_lossy(query).into_owned()
    }

    /// Verifies replacing an occupied slot drops the previous value (the cookie query slot used
    /// to leak it through a raw `ptr::write`).
    #[test]
    fn replace_slot_drops_the_previous_value() {
        use std::rc::Rc;
        let first = Rc::new(());
        let second = Rc::new(());
        let mut slot = None;
        replace_slot(&mut slot, Rc::clone(&first));
        assert_eq!(Rc::strong_count(&first), 2);
        replace_slot(&mut slot, Rc::clone(&second));
        assert_eq!(Rc::strong_count(&first), 1, "the replaced value must be dropped");
        assert_eq!(Rc::strong_count(&second), 2);
    }

    /// Verifies repeated cookie queries hand back the latest text and a valid pointer.
    #[test]
    fn cookie_query_pointer_tracks_the_latest_header() {
        unsafe {
            let a = CString::new("a=1").unwrap();
            let b = CString::new("b=2").unwrap();
            let first = CStr::from_ptr(elephc_web_cookie_query(a.as_ptr())).to_str().unwrap().to_owned();
            let second = CStr::from_ptr(elephc_web_cookie_query(b.as_ptr())).to_str().unwrap().to_owned();
            assert_eq!((first.as_str(), second.as_str()), ("a=1", "b=2"));
        }
    }

    /// Verifies ini quantities parse like php's: suffixes, hex, octal and negatives.
    #[test]
    fn ini_quantities_follow_zend_atol() {
        assert_eq!(parse_ini_quantity("1000"), Some(1000));
        assert_eq!(parse_ini_quantity("2K"), Some(2048));
        assert_eq!(parse_ini_quantity("1M"), Some(1 << 20));
        assert_eq!(parse_ini_quantity("0x10"), Some(16));
        assert_eq!(parse_ini_quantity("010"), Some(8));
        assert_eq!(parse_ini_quantity("-1"), Some(-1));
        assert_eq!(parse_ini_quantity("abc"), None);
    }

    /// Verifies the encoder leaves only ASCII letters and digits readable.
    #[test]
    fn encoding_escapes_every_other_byte() {
        let mut out = Vec::new();
        encode_component(b"a b+c%\0[]", &mut out);
        assert_eq!(show(&out), "a%20b%2Bc%25%00%5B%5D");
    }

    /// Verifies cookie syntax: `;` splitting, raw names, `rawurldecode` values, kept spaces.
    #[test]
    fn cookie_fields_follow_php() {
        let (query, exceeded) = cookie_query(b"a=1; b=%41+b;\tc = 2 ;d", 1000);
        assert!(!exceeded);
        assert_eq!(show(&query), "a=1&b=A%2Bb&c%20=%202%20&d=");
        let (query, _) = cookie_query(b"a%20b=1; a+b=2", 1000);
        assert_eq!(show(&query), "a%2520b=1&a%2Bb=2");
    }

    /// Verifies the first plain cookie of a name wins, by mangled name, while brackets still write.
    #[test]
    fn first_plain_cookie_wins() {
        let (query, _) = cookie_query(b"a=1; a=2; a.b=3; a_b=4; a[x]=5; a=6", 1000);
        assert_eq!(show(&query), "a=1&a%2Eb=3&a%5Bx%5D=5");
        let (query, _) = cookie_query(b"a[=1; a[=2", 1000);
        assert_eq!(show(&query), "a%5B=1");
    }

    /// Verifies the scan stops after `max_vars` cookies and reports the excess, counting
    /// duplicates and blank segments the way php does (blanks do not count).
    #[test]
    fn cookie_scan_is_bounded() {
        let header = (0..5000).map(|i| format!("c{i}=1")).collect::<Vec<_>>().join("; ");
        let (query, exceeded) = cookie_query(header.as_bytes(), 1000);
        assert!(exceeded);
        assert_eq!(query.iter().filter(|&&b| b == b'&').count(), 999);
        let (_, exceeded) = cookie_query(b"a=1; ; b=2;  ;c=3", 3);
        assert!(!exceeded);
    }

    /// Verifies an empty or bracket-leading name registers nothing and names are mangled.
    #[test]
    fn cookie_roots_follow_the_engine_rules() {
        assert!(cookie_root(b"").is_none());
        assert!(cookie_root(b"[a]").is_none());
        let root = cookie_root(b" a.b c").unwrap();
        assert_eq!((root.key.as_slice(), root.leaf), (&b"a_b_c"[..], true));
        let root = cookie_root(b"a.b[c]").unwrap();
        assert_eq!((root.key.as_slice(), root.leaf), (&b"a_b"[..], false));
        let root = cookie_root(b"a[b.c").unwrap();
        assert_eq!((root.key.as_slice(), root.leaf), (&b"a_b_c"[..], true));
    }
}
