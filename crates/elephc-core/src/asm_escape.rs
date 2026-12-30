//! The single assembler-string escaper shared by runtime data emission and debug info.
//!
//! Escape rules: `\n` for newline, `\t` for tab, `\\` for backslash, `\"` for double
//! quote, `\NNN` (3-digit octal) for any other byte, including null and high bytes.

/// Escapes `bytes` for use inside a double-quoted assembler string literal.
pub fn escaped_bytes(bytes: &[u8]) -> String {
    let mut escaped = String::new();
    for &byte in bytes {
        match byte {
            b'\n' => escaped.push_str("\\n"),
            b'\t' => escaped.push_str("\\t"),
            b'\\' => escaped.push_str("\\\\"),
            b'"' => escaped.push_str("\\\""),
            0x20..=0x7e => escaped.push(byte as char),
            _ => escaped.push_str(&format!("\\{:03o}", byte)),
        }
    }
    escaped
}
