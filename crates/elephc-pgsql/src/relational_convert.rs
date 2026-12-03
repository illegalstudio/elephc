//! Purpose:
//! Converts PHP scalar values into the representations returned by pg_convert.
//!
//! Called from:
//! - The elephc_pg_convert_value bridge entry used by pg_convert and DML.
//!
//! Key details:
//! - Numeric values retain their PHP types. Validated numeric text stays text.
//! - Metadata-driven default omission and NOT NULL checks run in the caller.

use super::escape;
use crate::ffi;
use regex::bytes::Regex;
use std::sync::LazyLock;

/// Compiles the extension's fixed, ASCII-only value formats once per process.
static FORMATS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    let date = r"[0-9]{4}[-/][0-9]{1,2}[-/][0-9]{1,2}";
    let time = r"[0-9]{1,2}:[0-9]{1,2}(?::[0-9]{1,2})?";
    let zone = r"(?:[+-][0-9]{1,4}(?::[0-9]{1,2})?|[-a-zA-Z_/+]{1,50})";
    let date_unit = "millenniums|millennia|millennium|mil|mils|centuries|century|cent|c|decades|decade|dec|decs|years|year|y|months|month|mon|weeks|week|w|days|day|d";
    let unit = format!("{date_unit}|hours|hour|hr|hrs|h|minutes|minute|mins|min|m|seconds|second|secs|sec|s");
    let number = r"(?:[+-]?[ \t]+)?[0-9]+(?:\.[0-9]*)?[ \t]*";
    let interval = format!(
        r"(?:@?[ \t]+)?(?:(?:{number}(?:{unit}))+|(?:{number}(?:{date_unit}))+(?:[+-]?[ \t]+(?:[0-9]+[ \t]+)+(?:[0-9]{{1,2}}:){{0,2}}[0-9]{{0,2}})?)"
    );
    [
        r"[+-]?[0-9]+".into(),
        r"[-+]?[0-9]*\.?[0-9]+(?:[eE][-+]?[0-9]+)?".into(),
        r"[+-]?inf(?:inity)?".into(),
        format!(r"{date}(?:(?:[ \t]+|T){time}(?:\.[0-9]+)?(?:[ \t]*{zone})?)?"),
        date.into(),
        time.into(),
        format!("{interval}(?:[ \\t]+ago)?"),
        r"(?:[0-9a-f]{2}:){5}[0-9a-f]{2}".into(),
    ]
    .into_iter()
    .map(|s| Regex::new(&format!(r"(?i-u)\A(?:{s})\z")).expect("valid pgsql type pattern"))
    .collect()
});

/// Formats a string SQL value, optionally adding quotes, and marks it as PHP text.
fn text(bytes: &[u8], quote: bool) -> Vec<u8> {
    let mut out = vec![b's'];
    if quote {
        out.push(b'\'');
    }
    out.extend_from_slice(bytes);
    if quote {
        out.push(b'\'');
    }
    out
}

/// Records an expected PHP input type for a TypeError in the public wrapper.
fn type_error(expected: &str) -> Vec<u8> {
    [b"t", expected.as_bytes()].concat()
}

/// Accepts dotted IPv4 and compressed IPv6 with the optional prefix size php-src permits.
fn network(bytes: &[u8]) -> bool {
    let Ok(value) = std::str::from_utf8(bytes) else {
        return false;
    };
    let (address, subnet) = value.split_once('/').map_or((value, None), |(a, b)| (a, Some(b)));
    if subnet.is_some_and(|n| n.is_empty() || n.len() > 3 || !n.bytes().all(|v| v.is_ascii_digit())) {
        return false;
    }
    let (address, scope) = address.split_once('%').map_or((address, None), |(a, b)| (a, Some(b)));
    if scope.is_some_and(|s| {
        !address.starts_with("fe80:") || s.is_empty() || !s.bytes().all(|v| v.is_ascii_alphanumeric())
    }) {
        return false;
    }
    if address.contains(':') {
        return address.parse::<std::net::Ipv6Addr>().is_ok();
    }
    let mut parts = address.split('.');
    (0..4).all(|_| {
        parts.next().is_some_and(|s| {
            !s.is_empty()
                && s.len() <= 3
                && (s.len() < 3 || !s.starts_with('0'))
                && s.bytes().all(|c| c.is_ascii_digit())
                && s.parse::<u8>().is_ok()
        })
    }) && parts.next().is_none()
}

/// Implements the type-specific representation and validation rules for a single column.
pub(super) unsafe fn value(conn: ffi::Connection, ty: &[u8], kind: &[u8], bytes: &[u8], flags: i64) -> Vec<u8> {
    if kind == b"NULL" {
        return text(b"NULL", false);
    }
    let string = kind == b"string";
    match ty {
        b"bool" | b"boolean" => {
            let literal = match (kind, bytes) {
                (b"string", b"") => "NULL",
                (b"boolean" | b"integer", b"0" | b"") => "'f'",
                (b"boolean" | b"integer", _) => "'t'",
                (b"string", b"t" | b"T" | b"y" | b"Y" | b"true" | b"True" | b"yes" | b"Yes" | b"1") => "'t'",
                (b"string", b"f" | b"F" | b"n" | b"N" | b"false" | b"False" | b"no" | b"No" | b"0") => "'f'",
                (b"string", _) => return b"vbool".to_vec(),
                _ => return type_error("string|null|int|bool"),
            };
            text(literal.as_bytes(), false)
        }
        b"oid" | b"int2" | b"int4" | b"int8" | b"integer" | b"smallint" | b"bigint" | b"reltime" | b"abstime"
        | b"tinterval" => {
            if string && bytes.is_empty() {
                return text(b"NULL", false);
            }
            if kind == b"integer" || kind == b"double" {
                return b"i".to_vec();
            }
            if string && FORMATS[0].is_match(bytes) {
                if matches!(ty, b"reltime" | b"abstime" | b"tinterval") {
                    if !bytes.iter().all(u8::is_ascii_digit) {
                        return type_error("int|null");
                    }
                    return b"i".to_vec();
                }
                return text(bytes, false);
            }
            type_error("int|null")
        }
        b"float4" | b"float8" | b"double precision" | b"numeric" | b"real" | b"money" => {
            if kind == b"integer" {
                return b"i".to_vec();
            }
            if kind == b"double" {
                return b"f".to_vec();
            }
            if string && bytes.is_empty() {
                return text(b"NULL", false);
            }
            if string && FORMATS[1].is_match(bytes) {
                return text(bytes, false);
            }
            if string && FORMATS[2].is_match(bytes) {
                return text(bytes, true);
            }
            type_error(if ty == b"money" {
                "money|int|null"
            } else {
                "float|int|null"
            })
        }
        b"inet" | b"cidr" | b"timetz" | b"timestamp" | b"timestamptz" | b"date" | b"time" | b"interval"
        | b"macaddr" => {
            if !string {
                return type_error("string|null");
            }
            if bytes.is_empty() {
                return text(b"NULL", false);
            }
            let valid = match ty {
                b"inet" | b"cidr" => {
                    if !network(bytes) {
                        return b"vinet".to_vec();
                    }
                    true
                }
                b"date" => FORMATS[4].is_match(bytes),
                b"time" => FORMATS[5].is_match(bytes),
                b"interval" => FORMATS[6].is_match(bytes),
                b"macaddr" => FORMATS[7].is_match(bytes),
                _ if bytes.eq_ignore_ascii_case(b"now()") => return text(b"NOW()", false),
                _ => FORMATS[3].is_match(bytes),
            };
            if valid {
                text(bytes, true)
            } else {
                type_error("string|null")
            }
        }
        _ => {
            if matches!(kind, b"integer" | b"double") {
                return text(bytes, false);
            }
            if !string {
                return type_error("string|null");
            }
            let bytea = ty == b"bytea";
            if bytes.is_empty() && (bytea || flags & 4 != 0) {
                return text(b"NULL", false);
            }
            match escape(conn, i64::from(bytea), bytes) {
                Some(escaped) => text(&escaped, true),
                None => b"e".to_vec(),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    /// Quoted floats, IPv6 subnets and timestamp text follow the PHP conversion grammar.
    #[test]
    fn pgsql_relational_value_formats() {
        assert!(FORMATS[2].is_match(b"-Infinity"));
        assert!(FORMATS[3].is_match(b"2026-11-30 12:30:10.123+02:00"));
        assert!(!FORMATS[3].is_match(b"2026-11-30\n"));
        assert!(network(b"fe80::1%eth0/64"));
        assert!(!network(b"256.1.2.3"));
    }
}
