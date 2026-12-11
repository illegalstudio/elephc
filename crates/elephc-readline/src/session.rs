//! Purpose:
//! Runs one line at a time for `readline()` and for the callback interface: decides
//! between the editor and a plain read, feeds terminal bytes to the editor, and turns
//! what the editor reports into the events the compiler's prelude acts on.
//!
//! Called from:
//! - `crate::abi`, which owns the single `State` of the program's main thread.
//!
//! Key details:
//! - The editor runs when standard input is an interactive terminal with a usable
//!   `TERM`; otherwise the line is read plainly: the prompt is printed, nothing is
//!   echoed, and the bytes up to `\n` come back unchanged, as elephc's `readline()`
//!   always did on redirected input.
//! - Events: `EVENT_LINE` (a line is ready), `EVENT_EOF`, `EVENT_COMPLETE` (the
//!   prelude must run the PHP completion callback and call `completion_finish`), and
//!   `EVENT_NONE` (the callback interface consumed input without finishing a line).
//! - The callback interface follows GNU's `rl_callback_*`: installing prepares the
//!   terminal and prints the prompt; a finished line restores the terminal before the
//!   PHP handler runs (`in_handler` off); afterwards `callback_after` starts the next
//!   line only if the handler neither removed nor reinstalled itself.
//! - Output for the terminal is collected and written once per call, before the
//!   session blocks or returns to PHP; the bell goes to standard error like GNU's.
//! - The only read with a timeout is GNU's isearch check after an Escape: an
//!   incremental search waits 0.1 s for the next byte before taking the Escape as the
//!   key that ends it (`lone_search_escape`).

use std::collections::VecDeque;

use crate::editor::{Carried, CompletionRequest, Context, Editor, Outcome};
use crate::history::{c_string, History};
use crate::keys::{Decoder, Key};
use crate::term;
use crate::vars::Vars;

/// Nothing to report: the callback interface consumed input.
pub const EVENT_NONE: i64 = 0;
/// A line is ready (`elephc_readline_line`).
pub const EVENT_LINE: i64 = 1;
/// End of input.
pub const EVENT_EOF: i64 = 2;
/// The PHP completion callback must run.
pub const EVENT_COMPLETE: i64 = 3;

/// The sequence that ends a bracketed paste.
const PASTE_END: &[u8] = b"\x1b[201~";
/// GNU's `_keyboard_input_timeout`: how long an incremental search waits for input
/// after an Escape (0.1 s; PHP never changes it).
const KEYBOARD_INPUT_TIMEOUT_US: i64 = 100_000;

/// One input item for the editor, in arrival order.
#[derive(Debug)]
enum Input {
    Key(Key),
    /// The text of a bracketed paste.
    Paste(Vec<u8>),
}

/// A line being edited on the terminal.
#[derive(Debug)]
struct EditLine {
    editor: Editor,
    decoder: Decoder,
    queue: VecDeque<Input>,
    /// The text of a bracketed paste being received.
    paste: Option<Vec<u8>>,
    cols: usize,
    rows: usize,
}

/// The line in progress.
#[derive(Debug)]
enum Line {
    Edit(Box<EditLine>),
    Plain,
}

/// Everything the bridge keeps between calls.
#[derive(Debug, Default)]
pub struct State {
    pub vars: Vars,
    pub history: History,
    /// Whether PHP registered a completion function.
    pub has_completion_function: bool,
    line: Option<Line>,
    callback_installed: bool,
    /// GNU's `in_handler`: the callback interface has a line set up.
    in_handler: bool,
    /// The last finished line.
    accepted: Vec<u8>,
    pending: Option<CompletionRequest>,
    candidates: Vec<Vec<u8>>,
    /// GNU keeps one kill ring and one last search string for the whole program.
    carried: Carried,
    initialized: bool,
    out: Vec<u8>,
    /// Bells rung since the last flush.
    bell: u32,
}

impl State {
    /// GNU's one-time initialization: `rl_terminal_name` comes from `TERM`.
    fn initialize(&mut self) {
        if self.initialized {
            return;
        }
        self.initialized = true;
        self.vars.terminal_name = std::env::var_os("TERM")
            .map(|term| term.as_encoded_bytes().to_vec())
            .unwrap_or_default();
    }

    /// Starts a line under `prompt` (GNU's `readline_internal_setup`): the line
    /// variables are reset and the prompt is shown.
    fn setup_line(&mut self, prompt: &[u8]) {
        self.initialize();
        let prompt = c_string(prompt).to_vec();
        self.vars.prompt = prompt.clone();
        self.vars.line.clear();
        self.vars.point = 0;
        self.vars.mark = 0;
        self.vars.done = 0;
        self.pending = None;
        self.history.start_using();
        if term::editing_available() && term::enter_raw() {
            let (cols, rows) = term::window_size();
            let mut editor = Editor::new(&prompt);
            editor.set_carried(std::mem::take(&mut self.carried));
            self.line = Some(Line::Edit(Box::new(EditLine {
                editor,
                decoder: Decoder::new(),
                queue: VecDeque::new(),
                paste: None,
                cols,
                rows,
            })));
            self.drain();
        } else {
            self.line = Some(Line::Plain);
            self.out.extend_from_slice(&prompt);
        }
        self.flush();
    }

    /// Writes collected output and rings the bell once per `rl_ding`.
    fn flush(&mut self) {
        if self.bell > 0 {
            let bells = vec![0x07; std::mem::take(&mut self.bell) as usize];
            term::write_all(2, &bells);
        }
        if !self.out.is_empty() {
            term::write_all(1, &self.out);
            self.out.clear();
        }
    }

    /// Starts `readline()`.
    pub fn begin(&mut self, prompt: &[u8]) {
        self.setup_line(prompt);
    }

    /// Runs `readline()` until it has an event other than `EVENT_NONE`.
    pub fn step(&mut self) -> i64 {
        loop {
            match &self.line {
                None => return EVENT_EOF,
                Some(Line::Plain) => return self.plain_read(false),
                Some(Line::Edit(_)) => {}
            }
            let event = self.drain();
            if event != EVENT_NONE {
                return event;
            }
            let event = self.read_and_feed();
            if event != EVENT_NONE {
                return event;
            }
        }
    }

    /// Returns the last finished line.
    pub fn accepted(&self) -> &[u8] {
        &self.accepted
    }

    /// Reads one byte for the editor and processes it.
    fn read_and_feed(&mut self) -> i64 {
        match self.read_input() {
            Some(byte) => {
                self.feed(byte);
                let event = self.drain();
                if event != EVENT_NONE || !self.lone_search_escape() {
                    return event;
                }
                self.drain()
            }
            None => self.end_of_input(),
        }
    }

    /// GNU's isearch terminator check for `ESC`: when an incremental search reads an
    /// Escape, it waits up to the keyboard timeout for more input. With none, the
    /// Escape ends the search and is consumed: it is queued as `Control(0x1b)` and
    /// returns true. With some, the Escape stays the Meta prefix of the next key (or
    /// starts a cursor key or a bracketed paste), which ends the search and runs.
    fn lone_search_escape(&mut self) -> bool {
        let Some(Line::Edit(edit)) = &mut self.line else {
            return false;
        };
        if edit.paste.is_some() || !edit.queue.is_empty() || !edit.editor.waits_after_escape(&edit.decoder) {
            return false;
        }
        if term::input_available(0, KEYBOARD_INPUT_TIMEOUT_US) {
            return false;
        }
        edit.decoder.take_escape();
        edit.queue.push_back(Input::Key(Key::Control(0x1b)));
        true
    }

    /// Reads the next input byte: `pending_input` first, then the terminal. Handles
    /// window changes and resumes while waiting. `None` is end of input.
    fn read_input(&mut self) -> Option<u8> {
        loop {
            if self.vars.pending_input != 0 {
                let byte = self.vars.pending_input as u8;
                self.vars.pending_input = 0;
                return Some(byte);
            }
            self.handle_signals();
            self.flush();
            match term::read_byte(0) {
                term::Read::Byte(byte) => return Some(byte),
                term::Read::Eof => return None,
                term::Read::Interrupted => continue,
            }
        }
    }

    /// Reacts to a window size change or to a signal the process survived: the
    /// terminal is prepared again and the line redrawn on a fresh row.
    fn handle_signals(&mut self) {
        let resized = term::take_resized();
        let resumed = term::take_resumed();
        let Some(Line::Edit(edit)) = &mut self.line else {
            return;
        };
        if resumed || !term::raw_active() {
            term::enter_raw();
            edit.editor.display.on_new_line();
            edit.editor.dirty = true;
        }
        if resized {
            let (cols, rows) = term::window_size();
            edit.cols = cols;
            edit.rows = rows;
            edit.editor.dirty = true;
        }
        self.drain();
    }

    /// Passes one byte to the key decoder, or to the bracketed paste in progress.
    fn feed(&mut self, byte: u8) {
        let Some(Line::Edit(edit)) = &mut self.line else {
            return;
        };
        if let Some(paste) = &mut edit.paste {
            paste.push(byte);
            if paste.ends_with(PASTE_END) {
                let len = paste.len() - PASTE_END.len();
                paste.truncate(len);
                let text = edit.paste.take().unwrap_or_default();
                edit.queue.push_back(Input::Paste(text));
            }
            return;
        }
        let mut keys = Vec::new();
        edit.decoder.feed(byte, &mut keys);
        edit.queue.extend(keys.into_iter().map(Input::Key));
    }

    /// Runs the queued input through the editor and redraws. Returns the first event.
    fn drain(&mut self) -> i64 {
        let outcome = {
            let State {
                vars,
                history,
                line,
                out,
                bell,
                has_completion_function,
                ..
            } = self;
            let Some(Line::Edit(edit)) = line else {
                return EVENT_NONE;
            };
            let mut cx = Context {
                vars,
                history,
                out,
                bell,
                cols: edit.cols,
                rows: edit.rows,
                has_completion_function: *has_completion_function,
            };
            let mut outcome = Outcome::Continue;
            while let Some(input) = edit.queue.pop_front() {
                outcome = match input {
                    Input::Key(Key::PasteStart) => {
                        edit.paste = Some(Vec::new());
                        Outcome::Continue
                    }
                    Input::Key(key) => edit.editor.handle(key, &mut cx),
                    Input::Paste(text) => {
                        edit.editor.paste(&text, &mut cx);
                        Outcome::Continue
                    }
                };
                if outcome != Outcome::Continue {
                    break;
                }
            }
            if !edit.editor.is_paging() {
                edit.editor.sync(&mut cx);
            }
            outcome
        };
        self.conclude(outcome)
    }

    /// Turns an editor outcome into an event, ending the line when it is finished.
    fn conclude(&mut self, outcome: Outcome) -> i64 {
        match outcome {
            Outcome::Continue => {
                self.flush();
                EVENT_NONE
            }
            Outcome::Accept => self.finish_edit_line(false),
            Outcome::Eof => self.finish_edit_line(true),
            Outcome::Complete(request) => {
                self.pending = Some(request);
                self.candidates.clear();
                self.flush();
                EVENT_COMPLETE
            }
        }
    }

    /// End of input while editing: GNU accepts a non-empty line and reports EOF for an
    /// empty one.
    fn end_of_input(&mut self) -> i64 {
        let outcome = {
            let State {
                vars,
                history,
                line,
                out,
                bell,
                has_completion_function,
                ..
            } = self;
            let Some(Line::Edit(edit)) = line else {
                return EVENT_EOF;
            };
            let mut cx = Context {
                vars,
                history,
                out,
                bell,
                cols: edit.cols,
                rows: edit.rows,
                has_completion_function: *has_completion_function,
            };
            edit.editor.end_of_input(&mut cx)
        };
        self.conclude(outcome)
    }

    /// Ends an edited line: the screen moves past it (or erases it), the terminal is
    /// restored, and the line up to its first NUL byte becomes the result, as php-src
    /// copies GNU's line as a C string; `end` keeps counting every byte. `eof` reports
    /// end of input instead.
    fn finish_edit_line(&mut self, eof: bool) -> i64 {
        if let Some(Line::Edit(mut edit)) = self.line.take() {
            let mut cx = Context {
                vars: &mut self.vars,
                history: &mut self.history,
                out: &mut self.out,
                bell: &mut self.bell,
                cols: edit.cols,
                rows: edit.rows,
                has_completion_function: self.has_completion_function,
            };
            if !eof {
                edit.editor.finish_line(&mut cx);
            }
            edit.editor.teardown(&mut cx);
            self.carried = edit.editor.take_carried();
        }
        self.flush();
        term::leave_raw(eof);
        self.in_handler = false;
        self.vars.done = 1;
        if eof {
            self.vars.line.clear();
            self.vars.point = 0;
            self.accepted.clear();
            EVENT_EOF
        } else {
            self.accepted = c_string(&self.vars.line).to_vec();
            EVENT_LINE
        }
    }

    /// Reads a plain line: every byte up to `\n` (not included), or what is left at
    /// end of input. `one_byte` stops after a single byte for the callback interface.
    fn plain_read(&mut self, one_byte: bool) -> i64 {
        loop {
            let byte = if self.vars.pending_input != 0 {
                let byte = self.vars.pending_input as u8;
                self.vars.pending_input = 0;
                Some(byte)
            } else {
                match term::read_byte(0) {
                    term::Read::Byte(byte) => Some(byte),
                    term::Read::Eof => None,
                    term::Read::Interrupted => continue,
                }
            };
            match byte {
                Some(b'\n') => return self.finish_plain_line(false),
                Some(byte) => {
                    self.vars.line.push(byte);
                    self.vars.point = self.vars.line.len();
                    if one_byte {
                        return EVENT_NONE;
                    }
                }
                None => return self.finish_plain_line(self.vars.line.is_empty()),
            }
        }
    }

    /// Ends a plain line.
    fn finish_plain_line(&mut self, eof: bool) -> i64 {
        self.line = None;
        self.in_handler = false;
        self.vars.done = 1;
        if eof {
            self.vars.line.clear();
            self.vars.point = 0;
            self.accepted.clear();
            EVENT_EOF
        } else {
            self.vars.point = self.vars.line.len();
            self.accepted = self.vars.line.clone();
            EVENT_LINE
        }
    }

    /// The word and range of the pending completion.
    pub fn completion(&self) -> Option<&CompletionRequest> {
        self.pending.as_ref()
    }

    /// Adds one candidate returned by the PHP completion callback.
    pub fn completion_add(&mut self, candidate: &[u8]) {
        if self.pending.is_some() {
            self.candidates.push(candidate.to_vec());
        }
    }

    /// Applies the callback's answer (`is_array` false: it returned something else)
    /// and continues with the queued input. Returns the next event.
    pub fn completion_finish(&mut self, is_array: bool) -> i64 {
        let Some(request) = self.pending.take() else {
            return EVENT_NONE;
        };
        let candidates = std::mem::take(&mut self.candidates);
        let outcome = {
            let State {
                vars,
                history,
                line,
                out,
                bell,
                has_completion_function,
                ..
            } = self;
            let Some(Line::Edit(edit)) = line else {
                return EVENT_NONE;
            };
            let mut cx = Context {
                vars,
                history,
                out,
                bell,
                cols: edit.cols,
                rows: edit.rows,
                has_completion_function: *has_completion_function,
            };
            let outcome = edit.editor.finish_completion(request, is_array.then_some(candidates), &mut cx);
            if outcome == Outcome::Continue && !edit.editor.is_paging() {
                edit.editor.sync(&mut cx);
            }
            outcome
        };
        match self.conclude(outcome) {
            EVENT_NONE => self.drain(),
            event => event,
        }
    }

    /// `readline_callback_handler_install()`: replaces any installed handler and
    /// starts a line under `prompt`.
    pub fn callback_install(&mut self, prompt: &[u8]) {
        if self.callback_installed {
            self.callback_remove();
        }
        self.callback_installed = true;
        self.vars.prompt = c_string(prompt).to_vec();
        self.callback_newline();
    }

    /// GNU's `_rl_callback_newline`: sets up the next line of the callback interface.
    fn callback_newline(&mut self) {
        self.in_handler = true;
        let prompt = self.vars.prompt.clone();
        self.setup_line(&prompt);
    }

    /// `readline_callback_read_char()`: reads one byte and processes it.
    pub fn callback_read(&mut self) -> i64 {
        if !self.callback_installed {
            return EVENT_NONE;
        }
        if self.line.is_none() {
            self.callback_newline();
        }
        match &self.line {
            Some(Line::Plain) => self.plain_read(true),
            Some(Line::Edit(_)) => self.read_and_feed(),
            None => EVENT_NONE,
        }
    }

    /// Clears the line the PHP handler left, as GNU's `rl_callback_read_char` does when
    /// its first byte is not NUL ("If the user did not clear out the line, do it for
    /// him"), then starts the next line unless the handler removed or reinstalled itself.
    pub fn callback_after(&mut self) {
        if self.vars.line.first().is_some_and(|&byte| byte != 0) {
            self.vars.line.clear();
            self.vars.point = 0;
            self.vars.mark = 0;
        }
        if self.callback_installed && !self.in_handler {
            self.callback_newline();
        }
    }

    /// `readline_callback_handler_remove()`: restores the terminal, leaving the
    /// partial line on screen. Returns whether a handler was installed.
    pub fn callback_remove(&mut self) -> bool {
        if !self.callback_installed {
            return false;
        }
        self.callback_installed = false;
        if self.in_handler {
            self.in_handler = false;
            if let Some(Line::Edit(mut edit)) = self.line.take() {
                self.carried = edit.editor.take_carried();
            }
            self.flush();
            term::leave_raw(false);
        }
        self.line = None;
        self.pending = None;
        true
    }

    /// Returns whether a callback handler is installed.
    pub fn callback_installed(&self) -> bool {
        self.callback_installed
    }

    /// `readline_redisplay()`: redraws the prompt and line being edited.
    pub fn redisplay(&mut self) {
        if let Some(Line::Edit(edit)) = &mut self.line {
            let mut cx = Context {
                vars: &mut self.vars,
                history: &mut self.history,
                out: &mut self.out,
                bell: &mut self.bell,
                cols: edit.cols,
                rows: edit.rows,
                has_completion_function: self.has_completion_function,
            };
            edit.editor.redisplay(&mut cx);
        }
        self.flush();
    }

    /// `readline_on_new_line()`: the next redraw starts on the cursor's row.
    pub fn on_new_line(&mut self) {
        if let Some(Line::Edit(edit)) = &mut self.line {
            edit.editor.display.on_new_line();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vars::Var;

    /// A plain line keeps every byte but the final newline; `\r` stays.
    #[test]
    fn plain_lines_keep_carriage_returns() {
        let mut state = State {
            line: Some(Line::Plain),
            ..State::default()
        };
        state.vars.line = b"abc\r".to_vec();
        assert_eq!(state.finish_plain_line(false), EVENT_LINE);
        assert_eq!(state.accepted(), b"abc\r");
        assert_eq!(state.vars.point, 4);
        assert_eq!(state.vars.done, 1);
    }

    /// An edited line is returned up to its first NUL byte while the line buffer keeps
    /// every byte; a plain line keeps them all.
    #[test]
    fn edited_lines_stop_at_a_nul() {
        let mut state = State::default();
        state.vars.line = b"ab\0cd".to_vec();
        assert_eq!(state.finish_edit_line(false), EVENT_LINE);
        assert_eq!(state.accepted(), b"ab");
        assert_eq!(state.vars.line, b"ab\0cd");
        assert_eq!(state.vars.get_int(Var::End), 5);
        let mut state = State {
            line: Some(Line::Plain),
            ..State::default()
        };
        state.vars.line = b"ab\0cd".to_vec();
        assert_eq!(state.finish_plain_line(false), EVENT_LINE);
        assert_eq!(state.accepted(), b"ab\0cd");
    }

    /// After the handler, a line it left is cleared, unless its first byte is NUL.
    #[test]
    fn callback_after_clears_the_line_the_handler_left() {
        let mut state = State::default();
        state.vars.line = b"abcd".to_vec();
        state.vars.point = 2;
        state.vars.mark = 1;
        state.callback_after();
        assert!(state.vars.line.is_empty());
        assert_eq!((state.vars.point, state.vars.mark), (0, 0));
        state.vars.line = b"\0cd".to_vec();
        state.callback_after();
        assert_eq!(state.vars.line, b"\0cd");
    }

    /// End of input on an empty plain line is EOF and clears the line variables.
    #[test]
    fn plain_eof_clears_the_line() {
        let mut state = State {
            line: Some(Line::Plain),
            ..State::default()
        };
        assert_eq!(state.finish_plain_line(true), EVENT_EOF);
        assert!(state.vars.line.is_empty());
        assert!(state.line.is_none());
    }

    /// Removing a handler that was never installed reports false.
    #[test]
    fn removing_without_a_handler_fails() {
        let mut state = State::default();
        assert!(!state.callback_remove());
        assert!(!state.callback_installed());
    }
}
