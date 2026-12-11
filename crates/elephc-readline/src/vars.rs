//! Purpose:
//! The variables `readline_info()` reads and writes: GNU Readline's line buffer,
//! cursor, mark, prompt and completion settings, with GNU's initial values.
//!
//! Called from:
//! - `crate::abi` (`readline_info()`), `crate::editor` (the line being edited lives
//!   here), and `crate::session` (per-line resets).
//!
//! Key details:
//! - The editor edits `line` and `point` in place, so a PHP completion callback that
//!   calls `readline_info('line_buffer')` sees the line as it is on screen.
//! - `point` is stored as PHP set it or the editor left it; setting `line_buffer` does
//!   not move it, exactly like GNU (`readline_info('point')` can then exceed `end`).
//!   The editor clamps it onto the line before using it.
//! - Keys are matched case-insensitively by `crate::abi`, as php-src does.
//! - Setting `line_buffer` keeps every byte and sets `end` to their count, as php-src
//!   copies `Z_STRLEN` bytes; reading it stops at the first NUL byte, because php-src
//!   reads `rl_line_buffer` back as a C string.

/// Identifies one `readline_info()` variable; the numbering is the ABI contract with
/// the compiler's readline prelude.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Var {
    LineBuffer = 0,
    Point = 1,
    End = 2,
    Mark = 3,
    Done = 4,
    PendingInput = 5,
    Prompt = 6,
    TerminalName = 7,
    CompletionAppendCharacter = 8,
    CompletionSuppressAppend = 9,
    EraseEmptyLine = 10,
    LibraryVersion = 11,
    ReadlineName = 12,
    AttemptedCompletionOver = 13,
}

impl Var {
    /// Every variable in the order `readline_info()` lists them.
    pub const ALL: [Var; 14] = [
        Var::LineBuffer,
        Var::Point,
        Var::End,
        Var::Mark,
        Var::Done,
        Var::PendingInput,
        Var::Prompt,
        Var::TerminalName,
        Var::CompletionAppendCharacter,
        Var::CompletionSuppressAppend,
        Var::EraseEmptyLine,
        Var::LibraryVersion,
        Var::ReadlineName,
        Var::AttemptedCompletionOver,
    ];

    /// Maps the ABI number back to a variable.
    pub fn from_code(code: i64) -> Option<Var> {
        Var::ALL.get(usize::try_from(code).ok()?).copied()
    }
}

/// The library version `readline_info('library_version')` reports: the GNU Readline
/// release whose behaviour the bridge reproduces.
pub const LIBRARY_VERSION: &[u8] = b"8.3";

/// GNU Readline's application variables, as PHP observes them.
#[derive(Clone, Debug)]
pub struct Vars {
    /// `rl_line_buffer`.
    pub line: Vec<u8>,
    /// `rl_point`, unclamped.
    pub point: usize,
    /// `rl_mark`.
    pub mark: usize,
    /// `rl_done`.
    pub done: i64,
    /// `rl_pending_input`: a byte the editor reads before the terminal's next one.
    pub pending_input: i64,
    /// `rl_prompt`: the prompt of the current or last line.
    pub prompt: Vec<u8>,
    /// `rl_terminal_name`: `$TERM`, known once the first line has started.
    pub terminal_name: Vec<u8>,
    /// `rl_completion_append_character`; 0 appends nothing.
    pub completion_append_character: u8,
    /// `rl_completion_suppress_append`.
    pub completion_suppress_append: bool,
    /// `rl_erase_empty_line`.
    pub erase_empty_line: i64,
    /// `rl_readline_name`.
    pub readline_name: Vec<u8>,
    /// `rl_attempted_completion_over`.
    pub attempted_completion_over: i64,
}

impl Default for Vars {
    /// GNU's values before the first line is read.
    fn default() -> Self {
        Self {
            line: Vec::new(),
            point: 0,
            mark: 0,
            done: 0,
            pending_input: 0,
            prompt: Vec::new(),
            terminal_name: Vec::new(),
            completion_append_character: b' ',
            completion_suppress_append: false,
            erase_empty_line: 0,
            readline_name: b"other".to_vec(),
            attempted_completion_over: 0,
        }
    }
}

impl Vars {
    /// Returns the clamped cursor: on the line and on a character boundary.
    pub fn clamped_point(&self) -> usize {
        crate::text::floor_boundary(&self.line, self.point)
    }

    /// Returns an integer or boolean variable as PHP reads it.
    pub fn get_int(&self, var: Var) -> i64 {
        match var {
            Var::Point => self.point as i64,
            Var::End => self.line.len() as i64,
            Var::Mark => self.mark as i64,
            Var::Done => self.done,
            Var::PendingInput => self.pending_input,
            Var::CompletionSuppressAppend => i64::from(self.completion_suppress_append),
            Var::EraseEmptyLine => self.erase_empty_line,
            Var::AttemptedCompletionOver => self.attempted_completion_over,
            _ => 0,
        }
    }

    /// Returns a string variable as PHP reads it.
    pub fn get_string(&self, var: Var) -> Vec<u8> {
        match var {
            Var::LineBuffer => crate::history::c_string(&self.line).to_vec(),
            Var::Prompt => self.prompt.clone(),
            Var::TerminalName => self.terminal_name.clone(),
            Var::CompletionAppendCharacter => match self.completion_append_character {
                0 => Vec::new(),
                byte => vec![byte],
            },
            Var::LibraryVersion => LIBRARY_VERSION.to_vec(),
            Var::ReadlineName => self.readline_name.clone(),
            _ => Vec::new(),
        }
    }

    /// Sets an integer variable from PHP's `zval_get_long()` / `zend_is_true()` value.
    /// GNU stores these in C `int`s, so the value wraps to 32 bits like it does there.
    /// Read-only variables ignore the write.
    pub fn set_int(&mut self, var: Var, value: i64) {
        let int = i64::from(value as i32);
        match var {
            Var::Done => self.done = int,
            Var::CompletionSuppressAppend => self.completion_suppress_append = value != 0,
            Var::EraseEmptyLine => self.erase_empty_line = int,
            Var::AttemptedCompletionOver => self.attempted_completion_over = int,
            _ => {}
        }
    }

    /// Sets a string variable from PHP's converted string. The line buffer keeps every
    /// byte, the application name stops at the first NUL byte, and variables that take
    /// one character keep the first byte (0 for an empty string), as php-src does.
    pub fn set_string(&mut self, var: Var, value: &[u8]) {
        match var {
            Var::LineBuffer => self.line = value.to_vec(),
            Var::ReadlineName => self.readline_name = crate::history::c_string(value).to_vec(),
            Var::PendingInput => self.pending_input = i64::from(value.first().copied().unwrap_or(0)),
            Var::CompletionAppendCharacter => self.completion_append_character = value.first().copied().unwrap_or(0),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The initial values are the ones GNU Readline 8.3 reports through PHP.
    #[test]
    fn starts_with_gnu_defaults() {
        let vars = Vars::default();
        assert_eq!(vars.get_string(Var::ReadlineName), b"other");
        assert_eq!(vars.get_string(Var::CompletionAppendCharacter), b" ");
        assert_eq!(vars.get_string(Var::LibraryVersion), b"8.3");
        assert_eq!(vars.get_int(Var::End), 0);
        assert_eq!(vars.get_string(Var::TerminalName), b"");
    }

    /// Setting the line buffer leaves the point alone, and single-character variables
    /// keep the first byte.
    #[test]
    fn writes_follow_php_src() {
        let mut vars = Vars::default();
        vars.set_string(Var::LineBuffer, b"hey");
        assert_eq!(vars.get_int(Var::End), 3);
        assert_eq!(vars.get_int(Var::Point), 0);
        vars.set_string(Var::PendingInput, b"abc");
        assert_eq!(vars.get_int(Var::PendingInput), 97);
        vars.set_string(Var::CompletionAppendCharacter, b"");
        assert_eq!(vars.get_string(Var::CompletionAppendCharacter), b"");
        vars.set_int(Var::Point, 9);
        assert_eq!(vars.get_int(Var::Point), 0);
        vars.set_int(Var::Done, 1 << 32 | 5);
        assert_eq!(vars.get_int(Var::Done), 5);
    }

    /// A line buffer with a NUL byte keeps its length but reads back as a C string, as
    /// PHP 8.5 with GNU Readline 8.3 reports it; the application name stops at the NUL.
    #[test]
    fn line_buffer_keeps_bytes_after_a_nul() {
        let mut vars = Vars::default();
        vars.set_string(Var::LineBuffer, b"ab\0cd");
        assert_eq!(vars.get_string(Var::LineBuffer), b"ab");
        assert_eq!(vars.get_int(Var::End), 5);
        vars.set_string(Var::ReadlineName, b"na\0me");
        assert_eq!(vars.get_string(Var::ReadlineName), b"na");
    }
}
