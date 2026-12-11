//! Purpose:
//! Character navigation over the byte string the editor edits: where the previous and
//! next character start, how wide each one is on the screen, and what counts as a word.
//!
//! Called from:
//! - `crate::editor` (cursor motion, deletion, word commands) and `crate::render`
//!   (display widths).
//!
//! Key details:
//! - The line is a byte string, not a Rust `String`: PHP strings may hold any byte, and
//!   a line read through `quoted-insert` may contain invalid UTF-8. A valid UTF-8
//!   sequence is one character; every other byte is a character on its own.
//! - Zero-width characters (combining marks) belong to the character before them, so
//!   the cursor never stops between a base letter and its accent.
//! - Words follow GNU Readline's emacs commands: alphanumeric characters form words,
//!   everything else separates them. `unix-word-rubout` uses whitespace instead.

use unicode_width::UnicodeWidthChar;

/// One decoded unit of the line: a Unicode scalar or a stray byte.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Glyph {
    /// A complete, valid UTF-8 sequence.
    Char(char),
    /// A byte that does not start a valid UTF-8 sequence at this position.
    Byte(u8),
}

/// Decodes the unit that starts at `at`, returning it with its length in bytes.
///
/// `at` must be inside `bytes`. Overlong forms, surrogates and truncated sequences
/// decode as a single [`Glyph::Byte`], as `std::str::from_utf8` would reject them.
pub fn decode_at(bytes: &[u8], at: usize) -> (Glyph, usize) {
    let first = bytes[at];
    let len = match first {
        0x00..=0x7f => return (Glyph::Char(first as char), 1),
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => return (Glyph::Byte(first), 1),
    };
    let end = at + len;
    if end > bytes.len() {
        return (Glyph::Byte(first), 1);
    }
    match std::str::from_utf8(&bytes[at..end]) {
        Ok(text) => match text.chars().next() {
            Some(ch) => (Glyph::Char(ch), len),
            None => (Glyph::Byte(first), 1),
        },
        Err(_) => (Glyph::Byte(first), 1),
    }
}

/// Returns the display width of `glyph` as the line renderer prints it.
///
/// Control characters print as `^X` (two cells) and stray bytes as `\ooo` (four
/// cells), the way GNU Readline shows them; other characters use their Unicode width.
pub fn glyph_width(glyph: Glyph) -> usize {
    match glyph {
        Glyph::Byte(_) => 4,
        Glyph::Char(ch) if (ch as u32) < 0x20 || ch == '\u{7f}' => 2,
        Glyph::Char(ch) => UnicodeWidthChar::width(ch).unwrap_or(0),
    }
}

/// Returns whether `glyph` is a zero-width character that attaches to the one before.
fn is_zero_width(glyph: Glyph) -> bool {
    matches!(glyph, Glyph::Char(ch) if (ch as u32) >= 0x300 && UnicodeWidthChar::width(ch) == Some(0))
}

/// Returns the start of the character that begins at or before `at`.
///
/// Used to snap a position set from PHP (`readline_info('point')` never moves it, but
/// `line_buffer` can shrink under it) back onto a character boundary.
pub fn floor_boundary(bytes: &[u8], at: usize) -> usize {
    let at = at.min(bytes.len());
    let mut pos = 0;
    while pos < at {
        let next = next_char(bytes, pos);
        if next > at {
            return pos;
        }
        pos = next;
    }
    at
}

/// Returns the position after the character at `at`, including any zero-width
/// characters that follow it. At the end of the line it returns `at`.
pub fn next_char(bytes: &[u8], at: usize) -> usize {
    if at >= bytes.len() {
        return bytes.len();
    }
    let (_, len) = decode_at(bytes, at);
    let mut pos = at + len;
    while pos < bytes.len() {
        let (glyph, len) = decode_at(bytes, pos);
        if !is_zero_width(glyph) {
            break;
        }
        pos += len;
    }
    pos
}

/// Returns the start of the character before `at`, skipping back over zero-width
/// characters to their base. At the start of the line it returns 0.
pub fn prev_char(bytes: &[u8], at: usize) -> usize {
    let at = at.min(bytes.len());
    let mut pos = 0;
    let mut last = 0;
    while pos < at {
        last = pos;
        pos = next_char(bytes, pos);
    }
    last
}

/// Returns the glyph at `at`, or `None` at the end of the line.
pub fn glyph_at(bytes: &[u8], at: usize) -> Option<Glyph> {
    (at < bytes.len()).then(|| decode_at(bytes, at).0)
}

/// Returns whether `glyph` is a word constituent for the emacs word commands.
pub fn is_word_glyph(glyph: Glyph) -> bool {
    matches!(glyph, Glyph::Char(ch) if ch.is_alphanumeric())
}

/// Returns whether `glyph` is whitespace for `unix-word-rubout`: GNU's `whitespace()`,
/// a space or a tab (a newline is part of the word).
pub fn is_space_glyph(glyph: Glyph) -> bool {
    matches!(glyph, Glyph::Char(' ' | '\t'))
}

/// Returns the position `forward-word` moves to from `at`: past any non-word
/// characters, then past the word that follows.
pub fn forward_word(bytes: &[u8], at: usize) -> usize {
    let mut pos = at;
    while let Some(glyph) = glyph_at(bytes, pos) {
        if is_word_glyph(glyph) {
            break;
        }
        pos = next_char(bytes, pos);
    }
    while let Some(glyph) = glyph_at(bytes, pos) {
        if !is_word_glyph(glyph) {
            break;
        }
        pos = next_char(bytes, pos);
    }
    pos
}

/// Returns the position `backward-word` moves to from `at`: back over non-word
/// characters, then to the start of the word before them.
pub fn backward_word(bytes: &[u8], at: usize) -> usize {
    let mut pos = at;
    while pos > 0 {
        let prev = prev_char(bytes, pos);
        if glyph_at(bytes, prev).is_some_and(is_word_glyph) {
            break;
        }
        pos = prev;
    }
    while pos > 0 {
        let prev = prev_char(bytes, pos);
        if !glyph_at(bytes, prev).is_some_and(is_word_glyph) {
            break;
        }
        pos = prev;
    }
    pos
}

/// Returns the position `unix-word-rubout` deletes back to from `at`: back over
/// whitespace, then back to the previous whitespace.
pub fn backward_unix_word(bytes: &[u8], at: usize) -> usize {
    let mut pos = at;
    while pos > 0 {
        let prev = prev_char(bytes, pos);
        if !glyph_at(bytes, prev).is_some_and(is_space_glyph) {
            break;
        }
        pos = prev;
    }
    while pos > 0 {
        let prev = prev_char(bytes, pos);
        if glyph_at(bytes, prev).is_some_and(is_space_glyph) {
            break;
        }
        pos = prev;
    }
    pos
}

/// Returns the display width of `bytes` when printed by the line renderer.
pub fn display_width(bytes: &[u8]) -> usize {
    let mut pos = 0;
    let mut width = 0;
    while pos < bytes.len() {
        let (glyph, len) = decode_at(bytes, pos);
        width += glyph_width(glyph);
        pos += len;
    }
    width
}

/// Appends the printable form of `glyph` (its UTF-8 bytes, `^X`, or `\ooo`) to `out`.
pub fn push_printable(out: &mut Vec<u8>, glyph: Glyph) {
    match glyph {
        Glyph::Byte(byte) => out.extend_from_slice(format!("\\{byte:03o}").as_bytes()),
        Glyph::Char(ch) if (ch as u32) < 0x20 => {
            out.push(b'^');
            out.push(ch as u8 + b'@');
        }
        Glyph::Char('\u{7f}') => out.extend_from_slice(b"^?"),
        Glyph::Char(ch) => {
            let mut utf8 = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
        }
    }
}

/// Returns the length of the longest common prefix of `a` and `b` that ends on a
/// character boundary of both.
pub fn common_prefix_len(a: &[u8], b: &[u8]) -> usize {
    let mut pos = 0;
    loop {
        if pos >= a.len() || pos >= b.len() {
            return pos;
        }
        let (ga, la) = decode_at(a, pos);
        let (gb, lb) = decode_at(b, pos);
        if ga != gb || la != lb {
            return pos;
        }
        pos += la;
    }
}
