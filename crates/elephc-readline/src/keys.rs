//! Purpose:
//! Turns the raw bytes a terminal sends into key events: characters, control keys,
//! the Meta (Escape) prefix, and the cursor and editing keys xterm-compatible
//! terminals encode as `CSI` / `SS3` sequences.
//!
//! Called from:
//! - `crate::session`, once per input byte.
//!
//! Key details:
//! - Decoding is incremental: a sequence split across two `read()` calls (or two
//!   `readline_callback_read_char()` calls) is completed by the next byte, so the
//!   decoder keeps the partial sequence between calls.
//! - A lone Escape is a Meta prefix, as in GNU Readline's emacs keymap, so the decoder
//!   never needs a timeout: `ESC f` is `M-f`, `ESC [ C` is the right arrow. Only an
//!   incremental search treats an Escape nothing follows as a key of its own; the
//!   session waits for GNU's keyboard timeout and takes it out with `take_escape`.
//! - Unrecognised `CSI` sequences are consumed whole and reported as
//!   [`Key::Unknown`], so their parameter bytes are never inserted as text.

/// A decoded key press.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Key {
    /// A printable character, or a stray non-UTF-8 byte (`Byte`).
    Char(char),
    /// A byte that is not part of a valid UTF-8 sequence.
    Byte(u8),
    /// A C0 control character or DEL, as its raw byte (`0x01` is `C-a`).
    Control(u8),
    /// `ESC` followed by another key: GNU's Meta prefix.
    Meta(Box<Key>),
    /// Cursor keys.
    Up,
    Down,
    Left,
    Right,
    /// `Ctrl` or `Alt` with Left / Right: word motion in GNU's default bindings.
    WordLeft,
    WordRight,
    Home,
    End,
    Delete,
    /// `Ctrl` with Delete (`CSI 3;5~`): `kill-word` in GNU's default bindings.
    CtrlDelete,
    Insert,
    PageUp,
    PageDown,
    /// Bracketed paste markers (`CSI 200 ~` / `CSI 201 ~`).
    PasteStart,
    PasteEnd,
    /// A complete escape sequence the editor has no binding for.
    Unknown,
}

/// Where the decoder is inside a multi-byte input sequence.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Pending {
    /// Between keys.
    #[default]
    Idle,
    /// Inside a UTF-8 sequence: the bytes so far and the expected length.
    Utf8(Vec<u8>, usize),
    /// After `ESC`.
    Escape,
    /// After `ESC [`, collecting parameter and intermediate bytes.
    Csi(Vec<u8>),
    /// After `ESC O`.
    Ss3,
    /// After `ESC` and the start of a UTF-8 sequence: `M-` + a non-ASCII character.
    MetaUtf8(Vec<u8>, usize),
}

/// Incremental decoder from terminal bytes to [`Key`]s.
#[derive(Clone, Debug, Default)]
pub struct Decoder {
    pending: Pending,
}

impl Decoder {
    /// Creates a decoder with no partial sequence.
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether a partial sequence is waiting for more bytes.
    #[cfg(test)]
    pub fn is_idle(&self) -> bool {
        self.pending == Pending::Idle
    }

    /// Returns whether a lone Escape is waiting for the byte after it.
    pub fn pending_escape(&self) -> bool {
        self.pending == Pending::Escape
    }

    /// Drops a lone Escape waiting for the byte after it, which then starts no key.
    pub fn take_escape(&mut self) {
        if self.pending == Pending::Escape {
            self.pending = Pending::Idle;
        }
    }

    /// Feeds one byte, appending every key it completes to `keys`.
    ///
    /// Usually zero or one key; a byte that breaks a pending UTF-8 sequence completes
    /// the stray bytes before it as well as its own key.
    pub fn feed(&mut self, byte: u8, keys: &mut Vec<Key>) {
        match std::mem::take(&mut self.pending) {
            Pending::Idle => self.start(byte, false, keys),
            Pending::Utf8(bytes, want) => self.continue_utf8(bytes, want, byte, false, keys),
            Pending::MetaUtf8(bytes, want) => self.continue_utf8(bytes, want, byte, true, keys),
            Pending::Escape => match byte {
                b'[' => self.pending = Pending::Csi(Vec::new()),
                b'O' => self.pending = Pending::Ss3,
                _ => self.start(byte, true, keys),
            },
            Pending::Ss3 => keys.push(match byte {
                b'A' => Key::Up,
                b'B' => Key::Down,
                b'C' => Key::Right,
                b'D' => Key::Left,
                b'H' => Key::Home,
                b'F' => Key::End,
                _ => Key::Unknown,
            }),
            Pending::Csi(mut params) => {
                if (0x40..=0x7e).contains(&byte) {
                    keys.push(csi_key(&params, byte));
                    return;
                }
                if params.len() < 32 {
                    params.push(byte);
                }
                self.pending = Pending::Csi(params);
            }
        }
    }

    /// Starts a new key with `byte`; `meta` marks a key that followed `ESC`.
    fn start(&mut self, byte: u8, meta: bool, keys: &mut Vec<Key>) {
        let key = match byte {
            0x1b if !meta => {
                self.pending = Pending::Escape;
                return;
            }
            0x00..=0x1f | 0x7f => Key::Control(byte),
            0x20..=0x7e => Key::Char(byte as char),
            0xc2..=0xf4 => {
                let want = match byte {
                    0xc2..=0xdf => 2,
                    0xe0..=0xef => 3,
                    _ => 4,
                };
                self.pending = if meta {
                    Pending::MetaUtf8(vec![byte], want)
                } else {
                    Pending::Utf8(vec![byte], want)
                };
                return;
            }
            _ => Key::Byte(byte),
        };
        keys.push(if meta { Key::Meta(Box::new(key)) } else { key });
    }

    /// Adds `byte` to a pending UTF-8 sequence, emitting the character once complete.
    ///
    /// A byte that cannot continue the sequence ends it: each collected byte becomes a
    /// stray [`Key::Byte`] (GNU Readline inserts them one by one) and `byte` starts
    /// the next key.
    fn continue_utf8(&mut self, mut bytes: Vec<u8>, want: usize, byte: u8, meta: bool, keys: &mut Vec<Key>) {
        if byte & 0xc0 != 0x80 {
            for (index, &stray) in bytes.iter().enumerate() {
                let key = Key::Byte(stray);
                keys.push(if meta && index == 0 { Key::Meta(Box::new(key)) } else { key });
            }
            self.start(byte, false, keys);
            return;
        }
        bytes.push(byte);
        if bytes.len() < want {
            self.pending = if meta { Pending::MetaUtf8(bytes, want) } else { Pending::Utf8(bytes, want) };
            return;
        }
        match std::str::from_utf8(&bytes).ok().and_then(|text| text.chars().next()) {
            Some(ch) => {
                let key = Key::Char(ch);
                keys.push(if meta { Key::Meta(Box::new(key)) } else { key });
            }
            None => {
                for (index, &stray) in bytes.iter().enumerate() {
                    let key = Key::Byte(stray);
                    keys.push(if meta && index == 0 { Key::Meta(Box::new(key)) } else { key });
                }
            }
        }
    }
}

/// Maps a complete `CSI` sequence (`params` between `ESC [` and `final_byte`) to a key.
fn csi_key(params: &[u8], final_byte: u8) -> Key {
    let text = std::str::from_utf8(params).unwrap_or("");
    let mut fields = text.split(';');
    let first: u32 = fields.next().and_then(|field| field.parse().ok()).unwrap_or(1);
    let modifier: u32 = fields.next().and_then(|field| field.parse().ok()).unwrap_or(1);
    // xterm modifier codes: 2 Shift, 3 Alt, 5 Ctrl, combinations above that.
    let word_modifier = matches!(modifier, 3 | 5 | 7 | 9);
    match final_byte {
        b'A' => Key::Up,
        b'B' => Key::Down,
        b'C' if word_modifier => Key::WordRight,
        b'D' if word_modifier => Key::WordLeft,
        b'C' => Key::Right,
        b'D' => Key::Left,
        b'H' => Key::Home,
        b'F' => Key::End,
        b'~' => match first {
            1 | 7 => Key::Home,
            4 | 8 => Key::End,
            2 => Key::Insert,
            3 if modifier == 5 => Key::CtrlDelete,
            3 => Key::Delete,
            5 => Key::PageUp,
            6 => Key::PageDown,
            200 => Key::PasteStart,
            201 => Key::PasteEnd,
            _ => Key::Unknown,
        },
        _ => Key::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Feeds `bytes` and collects every completed key.
    fn decode(bytes: &[u8]) -> Vec<Key> {
        let mut decoder = Decoder::new();
        let mut keys = Vec::new();
        for &byte in bytes {
            decoder.feed(byte, &mut keys);
        }
        keys
    }

    /// Plain ASCII, control characters and DEL decode one byte at a time.
    #[test]
    fn decodes_ascii_and_controls() {
        assert_eq!(
            decode(b"a\x01\x7f"),
            vec![Key::Char('a'), Key::Control(0x01), Key::Control(0x7f)]
        );
    }

    /// Multi-byte UTF-8 characters arrive as one key, even split across feeds.
    #[test]
    fn decodes_utf8_across_feeds() {
        let mut decoder = Decoder::new();
        let mut keys = Vec::new();
        decoder.feed(0xc3, &mut keys);
        assert!(keys.is_empty());
        assert!(!decoder.is_idle());
        decoder.feed(0xa8, &mut keys);
        assert_eq!(keys, vec![Key::Char('è')]);
        assert_eq!(decode("日".as_bytes()), vec![Key::Char('日')]);
    }

    /// A broken sequence yields its bytes as stray bytes and keeps the next key.
    #[test]
    fn broken_utf8_reports_stray_bytes() {
        assert_eq!(decode(b"\xc3a"), vec![Key::Byte(0xc3), Key::Char('a')]);
        assert_eq!(decode(b"\xe6\x97\x1bx"), vec![Key::Byte(0xe6), Key::Byte(0x97), Key::Meta(Box::new(Key::Char('x')))]);
        assert_eq!(decode(b"\xffb"), vec![Key::Byte(0xff), Key::Char('b')]);
    }

    /// Arrow, Home/End and Delete keys decode from CSI and SS3 forms.
    #[test]
    fn decodes_cursor_keys() {
        assert_eq!(
            decode(b"\x1b[A\x1b[B\x1b[C\x1b[D\x1bOH\x1b[F\x1b[3~\x1b[1~\x1b[4~"),
            vec![
                Key::Up,
                Key::Down,
                Key::Right,
                Key::Left,
                Key::Home,
                Key::End,
                Key::Delete,
                Key::Home,
                Key::End
            ]
        );
    }

    /// Ctrl- and Alt-arrows are word motion; Shift-arrows are plain motion.
    #[test]
    fn decodes_modified_arrows() {
        assert_eq!(
            decode(b"\x1b[1;5C\x1b[1;3D\x1b[1;2C"),
            vec![Key::WordRight, Key::WordLeft, Key::Right]
        );
    }

    /// Ctrl-Delete is a key of its own (GNU binds `CSI 3;5~` to `kill-word`); Delete
    /// with other modifiers stays Delete.
    #[test]
    fn decodes_ctrl_delete() {
        assert_eq!(decode(b"\x1b[3;5~\x1b[3~\x1b[3;2~"), vec![Key::CtrlDelete, Key::Delete, Key::Delete]);
    }

    /// A lone Escape waits for the byte after it until the session takes it out.
    #[test]
    fn a_lone_escape_can_be_taken_out() {
        let mut decoder = Decoder::new();
        let mut keys = Vec::new();
        decoder.feed(0x1b, &mut keys);
        assert!(keys.is_empty() && decoder.pending_escape());
        decoder.take_escape();
        assert!(decoder.is_idle());
        decoder.feed(b'x', &mut keys);
        assert_eq!(keys, vec![Key::Char('x')]);
    }

    /// `ESC x` is Meta-x, including Meta with a control character or a UTF-8 one.
    #[test]
    fn escape_is_a_meta_prefix() {
        assert_eq!(
            decode(b"\x1bf\x1b\x7f"),
            vec![
                Key::Meta(Box::new(Key::Char('f'))),
                Key::Meta(Box::new(Key::Control(0x7f)))
            ]
        );
        assert_eq!(decode("\x1bé".as_bytes()), vec![Key::Meta(Box::new(Key::Char('é')))]);
    }

    /// Bracketed paste markers and unknown sequences are consumed whole.
    #[test]
    fn decodes_paste_markers_and_unknown_sequences() {
        assert_eq!(
            decode(b"\x1b[200~x\x1b[201~\x1b[99zq"),
            vec![Key::PasteStart, Key::Char('x'), Key::PasteEnd, Key::Unknown, Key::Char('q')]
        );
    }
}
