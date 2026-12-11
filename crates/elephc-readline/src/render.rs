//! Purpose:
//! Draws the prompt and the line being edited on the terminal and keeps track of where
//! the cursor is, so every edit can redraw the line in place, across wrapped rows.
//!
//! Called from:
//! - `crate::editor` after each batch of keys, before match listings, at accept time,
//!   and for `readline_redisplay()` / `readline_on_new_line()`.
//!
//! Key details:
//! - Redrawing is whole-line: move back to the start of the prompt line with
//!   relative cursor movements, clear to the end of the screen, print prompt and line,
//!   then move back to the point. That is simpler than GNU's diffing and gives the same
//!   picture; like GNU, it never moves to column 0 on its own, so output already on the
//!   prompt's row stays.
//! - Prompt text between `\001` and `\002` is invisible (GNU's
//!   `RL_PROMPT_START_IGNORE` / `RL_PROMPT_END_IGNORE`); the markers are not printed.
//!   ANSI escape sequences are invisible too, so a coloured prompt without markers
//!   still keeps the cursor in place.
//! - A prompt containing newlines prints everything up to its last newline once, when
//!   the line starts; only the last prompt line is redrawn.
//! - Wrapping models the terminal's auto-margin: a character that does not fit in the
//!   rest of a row moves to the next row, and a row filled exactly keeps the cursor on
//!   it until the next character is printed.

use crate::text::{self, Glyph};

/// The prompt split into what is printed once, what is redrawn, and its visible text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Prompt {
    /// The prompt as PHP passed it (`readline_info('prompt')`).
    pub raw: Vec<u8>,
    /// Everything up to and including the last newline, markers removed.
    pub prefix: Vec<u8>,
    /// The last line as printed, markers removed.
    pub line: Vec<u8>,
    /// The visible characters of the last line, for width computations.
    pub visible: Vec<u8>,
}

impl Prompt {
    /// Splits `raw` into its printed and visible parts.
    pub fn new(raw: &[u8]) -> Self {
        let split = raw.iter().rposition(|&byte| byte == b'\n').map(|at| at + 1).unwrap_or(0);
        let strip = |bytes: &[u8]| bytes.iter().copied().filter(|&byte| byte != 1 && byte != 2).collect::<Vec<u8>>();
        let last = &raw[split..];
        Self {
            raw: raw.to_vec(),
            prefix: strip(&raw[..split]),
            line: strip(last),
            visible: visible_part(last),
        }
    }
}

/// Returns the bytes of `line` that occupy screen cells: without `\001`..`\002`
/// regions and without ANSI escape sequences.
fn visible_part(line: &[u8]) -> Vec<u8> {
    let mut visible = Vec::with_capacity(line.len());
    let mut pos = 0;
    let mut hidden = false;
    while pos < line.len() {
        let byte = line[pos];
        match byte {
            1 => hidden = true,
            2 => hidden = false,
            0x1b if !hidden => {
                pos = skip_escape(line, pos);
                continue;
            }
            _ if hidden => {}
            _ => visible.push(byte),
        }
        pos += 1;
    }
    visible
}

/// Returns the position after the escape sequence that starts at `at` (an `ESC`).
fn skip_escape(line: &[u8], at: usize) -> usize {
    let mut pos = at + 1;
    match line.get(pos) {
        Some(b'[') => {
            pos += 1;
            while pos < line.len() && !(0x40..=0x7e).contains(&line[pos]) {
                pos += 1;
            }
            (pos + 1).min(line.len())
        }
        Some(b']') => {
            // OSC: up to BEL or ESC \.
            pos += 1;
            while pos < line.len() {
                if line[pos] == 0x07 {
                    return pos + 1;
                }
                if line[pos] == 0x1b && line.get(pos + 1) == Some(&b'\\') {
                    return pos + 2;
                }
                pos += 1;
            }
            pos
        }
        Some(_) => pos + 1,
        None => pos,
    }
}

/// A screen position relative to the first row of the redrawn prompt line.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Cell {
    row: usize,
    col: usize,
}

impl Cell {
    /// Advances past a character `width` cells wide on a `cols`-wide screen.
    fn advance(&mut self, width: usize, cols: usize) {
        if width == 0 {
            return;
        }
        if self.col + width > cols {
            self.row += 1;
            self.col = 0;
        }
        self.col += width;
    }

    /// Where the terminal shows the cursor: a filled row's pending wrap is the start of
    /// the next row.
    fn normalized(self, cols: usize) -> Cell {
        if self.col >= cols {
            Cell { row: self.row + 1, col: 0 }
        } else {
            self
        }
    }
}

/// What the renderer knows about the screen.
#[derive(Clone, Debug, Default)]
pub struct Display {
    /// Where the terminal cursor is, relative to the start of the redrawn prompt line.
    cursor: Cell,
    /// Rows the last drawing used, counted from the prompt line's first row.
    end_row: usize,
    /// Whether the prompt line is on screen and the cursor inside it.
    drawn: bool,
    /// Whether the multi-line prompt prefix still has to be printed.
    prefix_pending: bool,
    /// Whether the cursor sits on an empty row the drawing moved to because the line
    /// filled the row above exactly; accepting the line then needs no extra newline.
    blank_tail: bool,
}

impl Display {
    /// A display for a new line: the prompt prefix is printed by the first drawing.
    pub fn new_line() -> Self {
        Self {
            prefix_pending: true,
            ..Self::default()
        }
    }

    /// Forgets the drawn line (GNU's `rl_on_new_line`): the next drawing starts where
    /// the cursor is.
    pub fn on_new_line(&mut self) {
        self.drawn = false;
        self.cursor = Cell::default();
        self.end_row = 0;
        self.blank_tail = false;
    }

    /// Redraws `prompt` and `line` with the cursor at byte offset `point`.
    ///
    /// Every movement is relative to the cursor, like GNU's redisplay, so text printed
    /// on the row before the prompt (`echo "x"; readline("> ")`) stays on screen.
    pub fn refresh(&mut self, out: &mut Vec<u8>, prompt: &Prompt, line: &[u8], point: usize, cols: usize) {
        let cols = cols.max(1);
        if self.prefix_pending {
            out.extend_from_slice(&prompt.prefix);
            self.prefix_pending = false;
        }
        if self.drawn {
            move_cursor(out, b'A', self.cursor.row);
            move_cursor(out, b'D', self.cursor.col);
            out.extend_from_slice(b"\x1b[J");
        }
        out.extend_from_slice(&prompt.line);
        let mut cell = Cell::default();
        let mut pos = 0;
        while pos < prompt.visible.len() {
            let (glyph, len) = text::decode_at(&prompt.visible, pos);
            cell.advance(text::glyph_width(glyph), cols);
            pos += len;
        }
        let point = text::floor_boundary(line, point);
        let mut cursor = cell;
        let mut pos = 0;
        while pos < line.len() {
            if pos == point {
                cursor = cell;
            }
            let (glyph, len) = text::decode_at(line, pos);
            let width = text::glyph_width(glyph);
            if cell.col + width > cols && cell.col < cols && width > 0 {
                // A wide character does not fit: the terminal leaves the cell blank and
                // prints it on the next row.
                out.extend_from_slice(b"\r\n");
            }
            push_glyph(out, glyph);
            cell.advance(width, cols);
            pos += len;
        }
        if point >= line.len() {
            cursor = cell;
        }
        let mut end = cell;
        self.blank_tail = false;
        if end.col >= cols && point >= line.len() {
            // Exactly filled: move to the next row so the cursor shows where typing goes.
            out.extend_from_slice(b"\r\n");
            end = Cell { row: end.row + 1, col: 0 };
            self.blank_tail = true;
        }
        let cursor = cursor.normalized(cols);
        // A row filled exactly leaves the terminal cursor on its last cell.
        let actual_end = if end.col >= cols {
            Cell { row: end.row, col: cols - 1 }
        } else {
            end
        };
        move_cursor(out, b'A', actual_end.row.saturating_sub(cursor.row));
        if cursor.col > actual_end.col {
            move_cursor(out, b'C', cursor.col - actual_end.col);
        } else {
            move_cursor(out, b'D', actual_end.col - cursor.col);
        }
        self.cursor = cursor;
        self.end_row = end.row.max(cursor.row);
        self.drawn = true;
    }

    /// Moves the cursor below the drawn line and starts a fresh row there, as GNU does
    /// when a line is accepted or before it lists matches.
    pub fn finish(&mut self, out: &mut Vec<u8>) {
        self.prefix_pending = false;
        if self.drawn {
            move_cursor(out, b'B', self.end_row.saturating_sub(self.cursor.row));
        }
        if self.drawn && self.blank_tail {
            out.push(b'\r');
        } else {
            out.extend_from_slice(b"\r\n");
        }
        self.on_new_line();
    }

    /// Erases the drawn prompt line (`erase_empty_line`), leaving the cursor at the
    /// start of the row the prompt was on, like GNU's `\r` and clear-to-end.
    pub fn erase(&mut self, out: &mut Vec<u8>) {
        if self.drawn {
            move_cursor(out, b'A', self.cursor.row);
        }
        out.extend_from_slice(b"\r\x1b[J");
        self.on_new_line();
    }
}

/// Appends a cursor movement of `count` cells in direction `code` (`A` up, `B` down,
/// `C` right, `D` left); nothing for zero, since `ESC [ 0 D` would still move one.
fn move_cursor(out: &mut Vec<u8>, code: u8, count: usize) {
    if count == 0 {
        return;
    }
    out.extend_from_slice(format!("\x1b[{count}").as_bytes());
    out.push(code);
}

/// Appends the printed form of one glyph of the edited line.
fn push_glyph(out: &mut Vec<u8>, glyph: Glyph) {
    text::push_printable(out, glyph);
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Markers are stripped from the printed prompt and hide what they enclose.
    #[test]
    fn prompt_markers_and_escapes_are_invisible() {
        let prompt = Prompt::new(b"\x01\x1b[32m\x02php\x01\x1b[0m\x02 > ");
        assert_eq!(prompt.line, b"\x1b[32mphp\x1b[0m > ");
        assert_eq!(prompt.visible, b"php > ");
        let bare = Prompt::new(b"\x1b[1;31mred\x1b[0m> ");
        assert_eq!(bare.visible, b"red> ");
    }

    /// A multi-line prompt prints its leading lines once and redraws the last one.
    #[test]
    fn multi_line_prompt_prefix_is_printed_once() {
        let prompt = Prompt::new(b"first\nsecond> ");
        assert_eq!(prompt.prefix, b"first\n");
        assert_eq!(prompt.line, b"second> ");
        let mut display = Display::new_line();
        let mut out = Vec::new();
        display.refresh(&mut out, &prompt, b"x", 1, 80);
        assert!(out.starts_with(b"first\nsecond> x"));
        out.clear();
        display.refresh(&mut out, &prompt, b"xy", 2, 80);
        assert!(!out.windows(6).any(|window| window == b"first\n"));
    }

    /// The cursor moves back from the end of the line to the point.
    #[test]
    fn places_the_cursor_at_the_point() {
        let prompt = Prompt::new(b"> ");
        let mut display = Display::new_line();
        let mut out = Vec::new();
        display.refresh(&mut out, &prompt, b"abc", 1, 80);
        assert_eq!(out, b"> abc\x1b[2D");
        out.clear();
        display.refresh(&mut out, &prompt, b"abc", 3, 80);
        assert_eq!(out, b"\x1b[3D\x1b[J> abc");
    }

    /// A line longer than the screen wraps and the cursor is moved up to its row.
    #[test]
    fn wraps_long_lines() {
        let prompt = Prompt::new(b"> ");
        let mut display = Display::new_line();
        let mut out = Vec::new();
        display.refresh(&mut out, &prompt, b"abcdefghij", 0, 5);
        assert_eq!(out, b"> abcdefghij\x1b[2A");
        out.clear();
        display.refresh(&mut out, &prompt, b"abcdefghij", 10, 5);
        assert_eq!(out, b"\x1b[2D\x1b[J> abcdefghij");
        out.clear();
        display.finish(&mut out);
        assert_eq!(out, b"\r\n");
    }

    /// An exactly filled row moves the cursor to the next row when it is at the end, and
    /// accepting the line then adds no second newline.
    #[test]
    fn exact_fill_moves_to_the_next_row() {
        let prompt = Prompt::new(b"> ");
        let mut display = Display::new_line();
        let mut out = Vec::new();
        display.refresh(&mut out, &prompt, b"abc", 3, 5);
        assert_eq!(out, b"> abc\r\n");
        out.clear();
        display.finish(&mut out);
        assert_eq!(out, b"\r");
    }

    /// Control characters print as `^X` and count two cells.
    #[test]
    fn control_characters_print_as_caret_notation() {
        let prompt = Prompt::new(b"");
        let mut display = Display::new_line();
        let mut out = Vec::new();
        display.refresh(&mut out, &prompt, b"a\x01b", 3, 80);
        assert_eq!(out, b"a^Ab");
    }
}
