//! Purpose:
//! GNU Readline's emacs editing mode: the key bindings and the commands behind them,
//! history navigation and incremental search, the kill ring, undo, and the completion
//! commands, operating on the line stored in `crate::vars::Vars`.
//!
//! Called from:
//! - `crate::session`, once per decoded key, and when the prelude hands back the
//!   candidates of a PHP completion callback.
//!
//! Key details:
//! - The editor never blocks and never calls PHP. A key either changes the line, ends
//!   it (`Outcome::Accept` / `Outcome::Eof`), or asks for completion candidates
//!   (`Outcome::Complete`); the session reports that to the prelude and resumes with
//!   `finish_completion`.
//! - Drawing is deferred: commands mark the line dirty and the session redraws once a
//!   batch of input is consumed. Commands that print something else (match listings)
//!   bring the screen up to date first.
//! - History follows GNU: leaving an edited history line stores the edit in that
//!   entry; accepting a line never changes the history, so an entry edited and
//!   accepted without leaving it keeps its text.
//! - Unsupported GNU features (numeric arguments, keyboard macros, vi mode, inputrc)
//!   have no binding; their keys ring the bell or do nothing, as unbound keys do.

use std::collections::HashMap;

use crate::complete::{self, Matches};
use crate::history::History;
use crate::keys::Key;
use crate::render::{Display, Prompt};
use crate::text;
use crate::vars::Vars;

/// GNU's `rl_max_kills`.
const MAX_KILLS: usize = 10;

/// What a key did to the line.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Keep reading keys.
    Continue,
    /// The line in `Vars::line` is finished.
    Accept,
    /// End of input on an empty line.
    Eof,
    /// The prelude must run the PHP completion callback for this request.
    Complete(CompletionRequest),
}

/// Which completion command asked for matches (GNU's `what_to_do`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum What {
    /// `complete` (Tab): insert the match or the common prefix.
    Insert,
    /// `possible-completions`, or a second Tab: list the matches.
    List,
    /// `insert-completions` (M-*): insert every match.
    InsertAll,
}

/// A pending completion: the word, its position, and the state to compare against.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CompletionRequest {
    /// The completion command.
    pub what: What,
    /// Byte offset where the word starts.
    pub start: usize,
    /// Byte offset where it ends (the cursor).
    pub end: usize,
    /// The word itself.
    pub word: Vec<u8>,
    /// The line before completion, to tell whether completion changed it.
    saved_line: Vec<u8>,
    /// GNU's `last_completion_failed` before this attempt.
    saved_last_failed: bool,
}

/// The last command, for commands whose effect depends on what came before.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Last {
    #[default]
    Other,
    SelfInsert,
    Kill,
    Yank,
    Complete,
    YankLastArg,
}

/// State of an incremental history search.
#[derive(Clone, Debug)]
struct Search {
    reverse: bool,
    query: Vec<u8>,
    /// The line, point and history position before the search, for C-g.
    saved_line: Vec<u8>,
    saved_point: usize,
    saved_index: Option<usize>,
    /// Where the search started: line index (history length = the edited line) and offset.
    origin: (usize, usize),
    /// The current match: line index and byte offset.
    found: (usize, usize),
    failed: bool,
}

/// A listing waiting for the user: the `Display all N possibilities?` question or the
/// `--More--` pager.
#[derive(Clone, Debug)]
struct Pager {
    lines: Vec<Vec<u8>>,
    next: usize,
    asking: bool,
}

/// One-key prefixes and modes that change how the next key is read.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Prefix {
    #[default]
    None,
    CtrlX,
    Quoted,
    CharSearch { backward: bool },
}

/// The editing state of one line.
#[derive(Debug)]
pub struct Editor {
    /// The prompt being shown.
    pub prompt: Prompt,
    /// Screen bookkeeping.
    pub display: Display,
    /// Whether the screen is behind the line.
    pub dirty: bool,
    /// The history entry being edited; `None` is the new line.
    history_index: Option<usize>,
    /// The new line, saved while history entries are shown.
    new_line: Option<(Vec<u8>, usize)>,
    /// Entries whose edit was stored during this line, with their original text.
    originals: HashMap<usize, Vec<u8>>,
    /// The line as it was when it was loaded, for `revert-line`.
    line_original: Vec<u8>,
    kill_ring: Vec<Vec<u8>>,
    /// Ring index and range of the last yank, for `yank-pop`.
    yank: Option<(usize, usize, usize)>,
    /// History entry and range of the last `yank-last-arg`.
    last_arg: Option<(usize, usize, usize)>,
    undo: Vec<(Vec<u8>, usize)>,
    last: Last,
    prefix: Prefix,
    search: Option<Search>,
    pager: Option<Pager>,
    overwrite: bool,
    completion_changed_buffer: bool,
    last_completion_failed: bool,
}

/// What the editor needs from the session for one key.
pub struct Context<'a> {
    pub vars: &'a mut Vars,
    pub history: &'a mut History,
    /// Bytes for the terminal (stdout).
    pub out: &'a mut Vec<u8>,
    /// Set when the bell must ring (written to stderr, like GNU's `rl_ding`).
    pub bell: &'a mut bool,
    pub cols: usize,
    pub rows: usize,
    /// Whether PHP registered a completion function.
    pub has_completion_function: bool,
}

impl Editor {
    /// Starts editing an empty line under `prompt`.
    pub fn new(prompt: &[u8]) -> Self {
        Self {
            prompt: Prompt::new(prompt),
            display: Display::new_line(),
            dirty: true,
            history_index: None,
            new_line: None,
            originals: HashMap::new(),
            line_original: Vec::new(),
            kill_ring: Vec::new(),
            yank: None,
            last_arg: None,
            undo: Vec::new(),
            last: Last::Other,
            prefix: Prefix::None,
            search: None,
            pager: None,
            overwrite: false,
            completion_changed_buffer: false,
            last_completion_failed: false,
        }
    }

    /// Hands the program-wide kill ring to this line.
    pub fn set_kill_ring(&mut self, kill_ring: Vec<Vec<u8>>) {
        self.kill_ring = kill_ring;
    }

    /// Takes the kill ring back when the line ends.
    pub fn take_kill_ring(&mut self) -> Vec<Vec<u8>> {
        std::mem::take(&mut self.kill_ring)
    }

    /// Reacts to the end of the input stream like GNU: an empty line is end of file,
    /// anything else is accepted.
    pub fn end_of_input(&mut self, cx: &mut Context<'_>) -> Outcome {
        self.pager = None;
        if let Some(search) = self.search.take() {
            self.end_search(search, cx);
        }
        if cx.vars.line.is_empty() {
            Outcome::Eof
        } else {
            self.accept(cx)
        }
    }

    /// Redraws the line if a command changed it.
    pub fn sync(&mut self, cx: &mut Context<'_>) {
        if !self.dirty {
            return;
        }
        self.dirty = false;
        if let Some(search) = &self.search {
            let label = search_prompt(search);
            let prompt = Prompt::new(&label);
            let (line, point) = search_view(search, cx);
            self.display.refresh(cx.out, &prompt, &line, point, cx.cols);
            return;
        }
        let point = cx.vars.clamped_point();
        self.display.refresh(cx.out, &self.prompt, &cx.vars.line, point, cx.cols);
    }

    /// Forces a full redraw of the prompt and line on the current terminal row.
    pub fn redisplay(&mut self, cx: &mut Context<'_>) {
        self.dirty = true;
        self.sync(cx);
    }

    /// Ends the line on screen: the cursor moves below it, or the empty line is erased
    /// when `erase_empty_line` is set.
    pub fn finish_line(&mut self, cx: &mut Context<'_>) {
        self.search = None;
        self.sync(cx);
        if cx.vars.erase_empty_line != 0 && cx.vars.line.is_empty() {
            self.display.erase(cx.out);
        } else {
            self.display.finish(cx.out);
        }
    }

    /// Handles one key.
    pub fn handle(&mut self, key: Key, cx: &mut Context<'_>) -> Outcome {
        cx.vars.point = cx.vars.clamped_point();
        if cx.vars.mark > cx.vars.line.len() {
            cx.vars.mark = cx.vars.line.len();
        }
        if self.pager.is_some() {
            self.page(key, cx);
            return Outcome::Continue;
        }
        if self.search.is_some() {
            return self.search_key(key, cx);
        }
        match std::mem::take(&mut self.prefix) {
            Prefix::None => {}
            Prefix::Quoted => {
                self.quoted_insert(key, cx);
                self.last = Last::Other;
                return Outcome::Continue;
            }
            Prefix::CtrlX => {
                let outcome = self.ctrl_x(key, cx);
                self.last = Last::Other;
                return outcome;
            }
            Prefix::CharSearch { backward } => {
                self.char_search(key, backward, cx);
                self.last = Last::Other;
                return Outcome::Continue;
            }
        }
        let mut last = Last::Other;
        let outcome = self.dispatch(key, cx, &mut last);
        self.last = last;
        outcome
    }

    /// Runs the command bound to `key`; `last` receives the command class.
    fn dispatch(&mut self, key: Key, cx: &mut Context<'_>, last: &mut Last) -> Outcome {
        match key {
            Key::Char(ch) => {
                let mut utf8 = [0u8; 4];
                self.self_insert(ch.encode_utf8(&mut utf8).as_bytes(), cx);
                *last = Last::SelfInsert;
            }
            Key::Byte(byte) => {
                self.self_insert(&[byte], cx);
                *last = Last::SelfInsert;
            }
            Key::Control(byte) => return self.control(byte, cx, last),
            Key::Meta(inner) => return self.meta(*inner, cx, last),
            Key::Up => self.previous_history(cx),
            Key::Down => self.next_history(cx),
            Key::Left => self.move_to(text::prev_char(&cx.vars.line, cx.vars.point), cx),
            Key::Right => self.move_to(text::next_char(&cx.vars.line, cx.vars.point), cx),
            Key::WordLeft => self.move_to(text::backward_word(&cx.vars.line, cx.vars.point), cx),
            Key::WordRight => self.move_to(text::forward_word(&cx.vars.line, cx.vars.point), cx),
            Key::Home => self.move_to(0, cx),
            Key::End => self.move_to(cx.vars.line.len(), cx),
            Key::Delete => self.delete_char(cx),
            Key::Insert => self.overwrite = !self.overwrite,
            Key::PageUp | Key::PageDown | Key::Unknown | Key::PasteEnd => {}
            Key::PasteStart => {}
        }
        Outcome::Continue
    }

    /// Runs the command bound to a control character.
    fn control(&mut self, byte: u8, cx: &mut Context<'_>, last: &mut Last) -> Outcome {
        let point = cx.vars.point;
        match byte {
            0x00 => cx.vars.mark = point,
            0x01 => self.move_to(0, cx),
            0x02 => self.move_to(text::prev_char(&cx.vars.line, point), cx),
            0x04 => {
                if cx.vars.line.is_empty() {
                    return Outcome::Eof;
                }
                self.delete_char(cx);
            }
            0x05 => self.move_to(cx.vars.line.len(), cx),
            0x06 => self.move_to(text::next_char(&cx.vars.line, point), cx),
            0x07 => *cx.bell = true,
            0x08 | 0x7f => self.backward_delete_char(cx),
            0x09 => return self.complete(cx, last),
            0x0a | 0x0d => return self.accept(cx),
            0x0b => {
                self.kill(cx, point, cx.vars.line.len(), false);
                *last = Last::Kill;
            }
            0x0c => {
                cx.out.extend_from_slice(b"\x1b[H\x1b[2J");
                self.display.on_new_line();
                self.dirty = true;
            }
            0x0e => self.next_history(cx),
            0x0f => return self.accept(cx),
            0x10 => self.previous_history(cx),
            0x11 | 0x16 => self.prefix = Prefix::Quoted,
            0x12 => self.start_search(true, cx),
            0x13 => self.start_search(false, cx),
            0x14 => self.transpose_chars(cx),
            0x15 => {
                self.kill(cx, 0, point, true);
                *last = Last::Kill;
            }
            0x17 => {
                let start = text::backward_unix_word(&cx.vars.line, point);
                self.kill(cx, start, point, true);
                *last = Last::Kill;
            }
            0x18 => self.prefix = Prefix::CtrlX,
            0x19 => {
                self.yank(cx);
                *last = Last::Yank;
            }
            0x1d => self.prefix = Prefix::CharSearch { backward: false },
            0x1f => self.undo(cx),
            _ => {}
        }
        Outcome::Continue
    }

    /// Runs the command bound to `M-` + `key`. Upper-case letters run their lower-case
    /// binding, as in GNU's emacs keymap.
    fn meta(&mut self, key: Key, cx: &mut Context<'_>, last: &mut Last) -> Outcome {
        let point = cx.vars.point;
        match key {
            Key::Char(ch) => match ch.to_ascii_lowercase() {
                'b' => self.move_to(text::backward_word(&cx.vars.line, point), cx),
                'f' => self.move_to(text::forward_word(&cx.vars.line, point), cx),
                'd' => {
                    let end = text::forward_word(&cx.vars.line, point);
                    self.kill(cx, point, end, false);
                    *last = Last::Kill;
                }
                'u' => self.change_case(cx, CaseChange::Upper),
                'l' => self.change_case(cx, CaseChange::Lower),
                'c' => self.change_case(cx, CaseChange::Capitalize),
                't' => self.transpose_words(cx),
                'y' => {
                    if self.last == Last::Yank && self.yank_pop(cx) {
                        *last = Last::Yank;
                    } else {
                        *cx.bell = true;
                    }
                }
                'r' => self.revert_line(cx),
                '<' => self.beginning_of_history(cx),
                '>' => self.history_jump(None, cx),
                '?' | '=' => return self.request(What::List, cx, last),
                '*' => return self.request(What::InsertAll, cx, last),
                '\\' => self.delete_horizontal_space(cx),
                '.' | '_' => {
                    self.yank_last_arg(cx);
                    *last = Last::YankLastArg;
                }
                ' ' => cx.vars.mark = point,
                '#' => {
                    self.modify(cx, false);
                    cx.vars.line.insert(0, b'#');
                    cx.vars.point = 0;
                    return self.accept(cx);
                }
                _ => *cx.bell = true,
            },
            Key::Control(0x7f) | Key::Control(0x08) => {
                let start = text::backward_word(&cx.vars.line, point);
                self.kill(cx, start, point, true);
                *last = Last::Kill;
            }
            Key::Control(0x09) => self.self_insert(b"\t", cx),
            Key::Control(0x1d) => self.prefix = Prefix::CharSearch { backward: true },
            Key::Control(0x07) => *cx.bell = true,
            Key::Left | Key::WordLeft => self.move_to(text::backward_word(&cx.vars.line, point), cx),
            Key::Right | Key::WordRight => self.move_to(text::forward_word(&cx.vars.line, point), cx),
            _ => {}
        }
        Outcome::Continue
    }

    /// Runs the command bound to `C-x` + `key`.
    fn ctrl_x(&mut self, key: Key, cx: &mut Context<'_>) -> Outcome {
        match key {
            Key::Control(0x15) => self.undo(cx),
            Key::Control(0x18) => {
                let point = cx.vars.point;
                cx.vars.point = cx.vars.mark.min(cx.vars.line.len());
                cx.vars.mark = point;
                self.dirty = true;
            }
            Key::Control(0x07) => *cx.bell = true,
            _ => {}
        }
        Outcome::Continue
    }

    /// Moves the cursor.
    fn move_to(&mut self, point: usize, cx: &mut Context<'_>) {
        if point != cx.vars.point {
            cx.vars.point = point;
            self.dirty = true;
        }
    }

    /// Records an undo snapshot before a change. Consecutive insertions (`group`)
    /// share one snapshot, so one undo removes a typed word.
    fn modify(&mut self, cx: &mut Context<'_>, group: bool) {
        if !(group && self.last == Last::SelfInsert) {
            self.undo.push((cx.vars.line.clone(), cx.vars.point));
        }
        self.dirty = true;
    }

    /// Inserts `bytes` at the cursor (or over it in overwrite mode).
    fn self_insert(&mut self, bytes: &[u8], cx: &mut Context<'_>) {
        self.modify(cx, true);
        let point = cx.vars.point;
        if self.overwrite && point < cx.vars.line.len() {
            let next = text::next_char(&cx.vars.line, point);
            cx.vars.line.splice(point..next, bytes.iter().copied());
        } else {
            cx.vars.line.splice(point..point, bytes.iter().copied());
        }
        cx.vars.point = point + bytes.len();
    }

    /// Inserts `bytes` as one unit (yank, paste, completion).
    pub fn insert_text(&mut self, bytes: &[u8], cx: &mut Context<'_>) {
        self.modify(cx, false);
        let point = cx.vars.point;
        cx.vars.line.splice(point..point, bytes.iter().copied());
        cx.vars.point = point + bytes.len();
    }

    /// Inserts a bracketed paste: the mark goes to the start, `\r` becomes `\n`, and
    /// the text is cut at a NUL byte, as GNU's `rl_bracketed_paste_begin` does.
    pub fn paste(&mut self, pasted: &[u8], cx: &mut Context<'_>) {
        let pasted: Vec<u8> = crate::history::c_string(pasted)
            .iter()
            .map(|&byte| if byte == b'\r' { b'\n' } else { byte })
            .collect();
        cx.vars.mark = cx.vars.point;
        self.insert_text(&pasted, cx);
        self.last = Last::Other;
    }

    /// Replaces `start..end` with `bytes` and leaves the cursor after them.
    fn replace(&mut self, start: usize, end: usize, bytes: &[u8], cx: &mut Context<'_>) {
        self.modify(cx, false);
        cx.vars.line.splice(start..end, bytes.iter().copied());
        cx.vars.point = start + bytes.len();
    }

    /// `quoted-insert`: inserts the next key literally.
    fn quoted_insert(&mut self, key: Key, cx: &mut Context<'_>) {
        let mut bytes = Vec::new();
        push_key_bytes(&key, &mut bytes);
        if !bytes.is_empty() {
            self.insert_text(&bytes, cx);
        }
    }

    /// `delete-char`: deletes the character under the cursor, or rings the bell at the
    /// end of the line.
    fn delete_char(&mut self, cx: &mut Context<'_>) {
        let point = cx.vars.point;
        if point >= cx.vars.line.len() {
            *cx.bell = true;
            return;
        }
        self.modify(cx, false);
        let next = text::next_char(&cx.vars.line, point);
        cx.vars.line.drain(point..next);
    }

    /// `backward-delete-char`.
    fn backward_delete_char(&mut self, cx: &mut Context<'_>) {
        let point = cx.vars.point;
        if point == 0 {
            *cx.bell = true;
            return;
        }
        self.modify(cx, false);
        let prev = text::prev_char(&cx.vars.line, point);
        cx.vars.line.drain(prev..point);
        cx.vars.point = prev;
    }

    /// Kills `start..end` into the kill ring; consecutive kills append (forward) or
    /// prepend (`backward`) to the same entry.
    fn kill(&mut self, cx: &mut Context<'_>, start: usize, end: usize, backward: bool) {
        if start >= end {
            return;
        }
        self.modify(cx, false);
        let killed: Vec<u8> = cx.vars.line.drain(start..end).collect();
        cx.vars.point = start;
        if self.last == Last::Kill && !self.kill_ring.is_empty() {
            let top = self.kill_ring.last_mut().expect("checked non-empty");
            if backward {
                top.splice(0..0, killed);
            } else {
                top.extend_from_slice(&killed);
            }
        } else {
            self.kill_ring.push(killed);
            if self.kill_ring.len() > MAX_KILLS {
                self.kill_ring.remove(0);
            }
        }
    }

    /// `yank`: inserts the most recent kill.
    fn yank(&mut self, cx: &mut Context<'_>) {
        let Some(text) = self.kill_ring.last().cloned() else {
            *cx.bell = true;
            return;
        };
        let start = cx.vars.point;
        self.insert_text(&text, cx);
        self.yank = Some((self.kill_ring.len() - 1, start, cx.vars.point));
    }

    /// `yank-pop`: replaces the last yank with the next older kill.
    fn yank_pop(&mut self, cx: &mut Context<'_>) -> bool {
        let Some((index, start, end)) = self.yank else {
            return false;
        };
        if self.kill_ring.is_empty() || end > cx.vars.line.len() {
            return false;
        }
        let index = if index == 0 { self.kill_ring.len() - 1 } else { index - 1 };
        let text = self.kill_ring[index].clone();
        self.replace(start, end, &text, cx);
        self.yank = Some((index, start, cx.vars.point));
        true
    }

    /// `yank-last-arg`: inserts the last word of the previous history entry; repeated,
    /// replaces it with the last word of the entry before.
    fn yank_last_arg(&mut self, cx: &mut Context<'_>) {
        let (from, range) = match (self.last, self.last_arg) {
            (Last::YankLastArg, Some((entry, start, end))) => (entry, Some((start, end))),
            _ => (self.history_index.unwrap_or(cx.history.len()), None),
        };
        if from == 0 {
            *cx.bell = true;
            return;
        }
        let entry = from - 1;
        let word = cx
            .history
            .get(entry)
            .and_then(|line| line.split(|byte| byte.is_ascii_whitespace()).rfind(|word| !word.is_empty()))
            .map(<[u8]>::to_vec)
            .unwrap_or_default();
        let start = match range {
            Some((start, end)) if end <= cx.vars.line.len() => {
                self.replace(start, end, &word, cx);
                start
            }
            _ => {
                let start = cx.vars.point;
                self.insert_text(&word, cx);
                start
            }
        };
        self.last_arg = Some((entry, start, cx.vars.point));
    }

    /// `transpose-chars`.
    fn transpose_chars(&mut self, cx: &mut Context<'_>) {
        let line = &cx.vars.line;
        let mut point = cx.vars.point;
        if point == 0 || line.len() < 2 || text::next_char(line, 0) >= line.len() {
            *cx.bell = true;
            return;
        }
        if point >= line.len() {
            point = text::prev_char(line, point);
        }
        let first = text::prev_char(line, point);
        let second_end = text::next_char(line, point);
        let mut swapped = cx.vars.line[point..second_end].to_vec();
        swapped.extend_from_slice(&cx.vars.line[first..point]);
        self.replace(first, second_end, &swapped, cx);
    }

    /// `transpose-words`: swaps the words around the cursor, GNU's algorithm.
    fn transpose_words(&mut self, cx: &mut Context<'_>) {
        let line = cx.vars.line.clone();
        let w2_end = text::forward_word(&line, cx.vars.point);
        let w2_beg = text::backward_word(&line, w2_end);
        let w1_beg = text::backward_word(&line, w2_beg);
        let w1_end = text::forward_word(&line, w1_beg);
        if w1_beg == w2_beg || w2_beg < w1_end {
            *cx.bell = true;
            return;
        }
        let mut swapped = line[w2_beg..w2_end].to_vec();
        swapped.extend_from_slice(&line[w1_end..w2_beg]);
        swapped.extend_from_slice(&line[w1_beg..w1_end]);
        self.replace(w1_beg, w2_end, &swapped, cx);
    }

    /// `upcase-word`, `downcase-word`, `capitalize-word`.
    fn change_case(&mut self, cx: &mut Context<'_>, change: CaseChange) {
        let start = cx.vars.point;
        let end = text::forward_word(&cx.vars.line, start);
        if start == end {
            return;
        }
        let mut converted = Vec::with_capacity(end - start);
        let mut in_word = false;
        let mut pos = start;
        while pos < end {
            let (glyph, len) = text::decode_at(&cx.vars.line, pos);
            match glyph {
                text::Glyph::Char(ch) => {
                    let upper = match change {
                        CaseChange::Upper => true,
                        CaseChange::Lower => false,
                        CaseChange::Capitalize => !in_word,
                    };
                    let mapped: String = if upper { ch.to_uppercase().collect() } else { ch.to_lowercase().collect() };
                    converted.extend_from_slice(mapped.as_bytes());
                    in_word = ch.is_alphanumeric();
                }
                text::Glyph::Byte(byte) => {
                    converted.push(byte);
                    in_word = false;
                }
            }
            pos += len;
        }
        self.replace(start, end, &converted, cx);
    }

    /// `delete-horizontal-space`.
    fn delete_horizontal_space(&mut self, cx: &mut Context<'_>) {
        let line = &cx.vars.line;
        let mut start = cx.vars.point;
        while start > 0 && matches!(line[start - 1], b' ' | b'\t') {
            start -= 1;
        }
        let mut end = cx.vars.point;
        while end < line.len() && matches!(line[end], b' ' | b'\t') {
            end += 1;
        }
        if start != end {
            self.replace(start, end, &[], cx);
        }
    }

    /// `character-search` / `character-search-backward`: moves to the next occurrence of
    /// the character typed after the command.
    fn char_search(&mut self, key: Key, backward: bool, cx: &mut Context<'_>) {
        let mut target = Vec::new();
        push_key_bytes(&key, &mut target);
        if target.is_empty() {
            return;
        }
        let line = &cx.vars.line;
        let point = cx.vars.point;
        let found = if backward {
            (0..point).rev().find(|&at| line[at..].starts_with(&target))
        } else {
            let from = text::next_char(line, point);
            (from..line.len()).find(|&at| line[at..].starts_with(&target))
        };
        match found {
            Some(at) => self.move_to(at, cx),
            None => *cx.bell = true,
        }
    }

    /// `undo`.
    fn undo(&mut self, cx: &mut Context<'_>) {
        match self.undo.pop() {
            Some((line, point)) => {
                cx.vars.line = line;
                cx.vars.point = point;
                self.dirty = true;
            }
            None => *cx.bell = true,
        }
    }

    /// `revert-line`: back to the line as it was loaded, or to the original text of a
    /// history entry whose edit was stored when the cursor left it.
    fn revert_line(&mut self, cx: &mut Context<'_>) {
        let original = self
            .history_index
            .and_then(|index| self.originals.get(&index))
            .cloned()
            .unwrap_or_else(|| self.line_original.clone());
        cx.vars.line = original;
        cx.vars.point = cx.vars.line.len().min(cx.vars.point);
        self.undo.clear();
        self.dirty = true;
    }

    /// `accept-line`: returns the line. History entries changed by moving away from
    /// them keep their new text: GNU's `revert-all-at-newline` is off by default.
    fn accept(&mut self, cx: &mut Context<'_>) -> Outcome {
        cx.vars.done = 1;
        Outcome::Accept
    }

    /// Loads history entry `target` (`None` = the new line), storing the edit of the
    /// line being left into its entry, as GNU's `rl_maybe_replace_line` does.
    /// A target past the end of the list (a completion callback cleared it) leaves the
    /// line alone.
    fn history_jump(&mut self, target: Option<usize>, cx: &mut Context<'_>) {
        if target == self.history_index || target.is_some_and(|index| index >= cx.history.len()) {
            return;
        }
        match self.history_index {
            Some(index) => {
                if let Some(entry) = cx.history.get(index) {
                    if entry != cx.vars.line.as_slice() {
                        let entry = entry.to_vec();
                        self.originals.entry(index).or_insert(entry);
                        cx.history.replace(index, &cx.vars.line);
                    }
                }
            }
            None => self.new_line = Some((cx.vars.line.clone(), cx.vars.point)),
        }
        match target {
            Some(index) => {
                cx.vars.line = cx.history.get(index).unwrap_or_default().to_vec();
                cx.vars.point = cx.vars.line.len();
            }
            None => {
                let (line, point) = self.new_line.take().unwrap_or_default();
                cx.vars.line = line;
                cx.vars.point = point;
            }
        }
        self.history_index = target;
        self.line_original = cx.vars.line.clone();
        self.undo.clear();
        cx.vars.mark = 0;
        self.dirty = true;
    }

    /// `previous-history`. Like GNU's `rl_get_previous_history`, it does nothing while
    /// no entry was ever added, and rings the bell when there is no earlier entry.
    fn previous_history(&mut self, cx: &mut Context<'_>) {
        if !cx.history.allocated() {
            return;
        }
        let current = self.history_index.unwrap_or(cx.history.len());
        if current == 0 || current > cx.history.len() {
            *cx.bell = true;
            return;
        }
        self.history_jump(Some(current - 1), cx);
    }

    /// `beginning-of-history`: GNU's `rl_get_previous_history` back to the first entry,
    /// so it does nothing while no entry was ever added and rings the bell when the
    /// list is empty or the first entry is already shown; the line is kept then.
    fn beginning_of_history(&mut self, cx: &mut Context<'_>) {
        if !cx.history.allocated() {
            return;
        }
        if cx.history.len() == 0 || self.history_index == Some(0) {
            *cx.bell = true;
            return;
        }
        self.history_jump(Some(0), cx);
    }

    /// `next-history`.
    fn next_history(&mut self, cx: &mut Context<'_>) {
        match self.history_index {
            None => *cx.bell = true,
            Some(index) if index + 1 < cx.history.len() => self.history_jump(Some(index + 1), cx),
            Some(_) => self.history_jump(None, cx),
        }
    }

    /// Starts an incremental search (`C-r` / `C-s`).
    fn start_search(&mut self, reverse: bool, cx: &mut Context<'_>) {
        let index = self.history_index.unwrap_or(cx.history.len());
        self.search = Some(Search {
            reverse,
            query: Vec::new(),
            saved_line: cx.vars.line.clone(),
            saved_point: cx.vars.point,
            saved_index: self.history_index,
            origin: (index, cx.vars.point),
            found: (index, cx.vars.point),
            failed: false,
        });
        self.dirty = true;
    }

    /// Handles a key while an incremental search is active.
    fn search_key(&mut self, key: Key, cx: &mut Context<'_>) -> Outcome {
        let mut search = self.search.take().expect("search active");
        self.dirty = true;
        match key {
            Key::Char(_) | Key::Byte(_) | Key::Control(0x09) => {
                push_key_bytes(&key, &mut search.query);
                let from = search.found;
                search_step(&mut search, cx, from, true);
                if search.failed {
                    *cx.bell = true;
                }
                self.search = Some(search);
            }
            Key::Control(0x08) | Key::Control(0x7f) => {
                if search.query.is_empty() {
                    *cx.bell = true;
                } else {
                    let cut = text::prev_char(&search.query, search.query.len());
                    search.query.truncate(cut);
                    let origin = search.origin;
                    search.failed = false;
                    search.found = origin;
                    if !search.query.is_empty() {
                        search_step(&mut search, cx, origin, true);
                    }
                }
                self.search = Some(search);
            }
            Key::Control(0x12) | Key::Control(0x13) => {
                let reverse = matches!(key, Key::Control(0x12));
                if search.query.is_empty() {
                    // GNU reuses the last search string; with none, it just switches direction.
                    search.reverse = reverse;
                } else {
                    search.reverse = reverse;
                    let from = search.found;
                    search_step(&mut search, cx, from, false);
                    if search.failed {
                        *cx.bell = true;
                    }
                }
                self.search = Some(search);
            }
            Key::Control(0x07) => {
                cx.vars.line = search.saved_line;
                cx.vars.point = search.saved_point;
                self.history_index = search.saved_index;
                *cx.bell = true;
            }
            Key::Meta(inner) if *inner == Key::Control(0x07) => {
                cx.vars.line = search.saved_line;
                cx.vars.point = search.saved_point;
                self.history_index = search.saved_index;
            }
            other => {
                self.end_search(search, cx);
                if matches!(other, Key::Meta(_)) && other == Key::Meta(Box::new(Key::Control(0x1b))) {
                    return Outcome::Continue;
                }
                return self.handle(other, cx);
            }
        }
        Outcome::Continue
    }

    /// Ends a search, leaving the found line loaded at its history position.
    fn end_search(&mut self, search: Search, cx: &mut Context<'_>) {
        let (index, offset) = search.found;
        let target = (index < cx.history.len()).then_some(index);
        // Restore the pre-search line first, so leaving it records any edit correctly.
        cx.vars.line = search.saved_line.clone();
        cx.vars.point = search.saved_point;
        self.history_index = search.saved_index;
        if target != self.history_index {
            self.history_jump(target, cx);
        }
        if target.is_none() && index == cx.history.len() {
            // Matched in the line being edited: keep it.
        }
        cx.vars.point = offset.min(cx.vars.line.len());
        self.dirty = true;
    }

    /// `complete` (Tab): a second Tab that changed nothing lists the matches.
    fn complete(&mut self, cx: &mut Context<'_>, last: &mut Last) -> Outcome {
        let what = if self.last == Last::Complete && !self.completion_changed_buffer {
            What::List
        } else {
            What::Insert
        };
        self.request(what, cx, last)
    }

    /// Starts a completion: resets GNU's per-attempt defaults and either asks PHP for
    /// candidates or completes filenames directly.
    fn request(&mut self, what: What, cx: &mut Context<'_>, last: &mut Last) -> Outcome {
        *last = Last::Complete;
        cx.vars.completion_append_character = b' ';
        cx.vars.completion_suppress_append = false;
        let end = cx.vars.point;
        let start = if end == 0 { 0 } else { complete::word_start(&cx.vars.line, end) };
        let request = CompletionRequest {
            what,
            start,
            end,
            word: cx.vars.line[start..end].to_vec(),
            saved_line: cx.vars.line.clone(),
            saved_last_failed: self.last_completion_failed,
        };
        if cx.has_completion_function {
            return Outcome::Complete(request);
        }
        let matches = complete::filename_matches(&request.word);
        self.apply_completion(request, matches, cx)
    }

    /// Applies the PHP callback's answer: `candidates` is `None` when the callback did
    /// not return an array. GNU falls back to filename completion when no candidate
    /// matches, unless `attempted_completion_over` is set.
    pub fn finish_completion(&mut self, request: CompletionRequest, candidates: Option<Vec<Vec<u8>>>, cx: &mut Context<'_>) -> Outcome {
        let matches = candidates.and_then(|candidates| complete::from_candidates(&request.word, &candidates));
        let matches = if matches.is_some() || cx.vars.attempted_completion_over != 0 {
            cx.vars.attempted_completion_over = 0;
            matches
        } else {
            complete::filename_matches(&request.word)
        };
        let outcome = self.apply_completion(request, matches, cx);
        self.last = Last::Complete;
        if outcome == Outcome::Continue && cx.vars.done != 0 {
            return self.accept(cx);
        }
        outcome
    }

    /// GNU's `rl_complete_internal` from the computed matches on.
    fn apply_completion(&mut self, request: CompletionRequest, matches: Option<Matches>, cx: &mut Context<'_>) -> Outcome {
        let Some(matches) = matches else {
            *cx.bell = true;
            self.completion_changed_buffer = false;
            self.last_completion_failed = true;
            return Outcome::Continue;
        };
        let nontrivial = request.word != matches.replacement;
        if !matches.replacement.is_empty() {
            self.last_completion_failed = false;
        }
        cx.vars.point = request.end.min(cx.vars.line.len());
        match request.what {
            What::Insert => {
                if !matches.replacement.is_empty() {
                    self.replace(request.start, cx.vars.point, &matches.replacement, cx);
                }
                if matches.is_ambiguous() {
                    *cx.bell = true;
                } else {
                    self.append_to_match(&matches, nontrivial, cx);
                }
            }
            What::List => {
                if request.saved_last_failed && !matches.replacement.is_empty() && !matches.is_ambiguous() {
                    self.replace(request.start, cx.vars.point, &matches.replacement, cx);
                    self.append_to_match(&matches, nontrivial, cx);
                } else {
                    self.list_matches(&matches, cx);
                }
            }
            What::InsertAll => {
                let mut inserted = Vec::new();
                if matches.is_ambiguous() {
                    for alternative in &matches.alternatives {
                        inserted.extend_from_slice(alternative);
                        inserted.push(b' ');
                    }
                } else {
                    inserted.extend_from_slice(&matches.replacement);
                    inserted.push(b' ');
                }
                self.replace(request.start, cx.vars.point, &inserted, cx);
            }
        }
        self.completion_changed_buffer = cx.vars.line != request.saved_line;
        Outcome::Continue
    }

    /// GNU's `append_to_match`: a `/` after a directory, otherwise the completion
    /// character when the cursor is at the end of the line.
    fn append_to_match(&mut self, matches: &Matches, _nontrivial: bool, cx: &mut Context<'_>) {
        let point = cx.vars.point;
        let at_end = point == cx.vars.line.len();
        if matches.filenames && complete::is_directory(&matches.replacement) {
            let next = cx.vars.line.get(point).copied();
            let prev = point.checked_sub(1).and_then(|at| cx.vars.line.get(at)).copied();
            if (at_end && prev == Some(b'/')) || next == Some(b'/') {
                return;
            }
            self.insert_text(b"/", cx);
            return;
        }
        if at_end && !cx.vars.completion_suppress_append && cx.vars.completion_append_character != 0 {
            let character = [cx.vars.completion_append_character];
            self.insert_text(&character, cx);
        }
    }

    /// Lists matches below the line (GNU's `display_matches`), asking first from 100
    /// matches and paging screen by screen.
    fn list_matches(&mut self, matches: &Matches, cx: &mut Context<'_>) {
        self.sync(cx);
        self.display.finish(cx.out);
        if !matches.is_ambiguous() {
            cx.out.extend_from_slice(&complete::printable(&matches.replacement, matches.filenames));
            cx.out.extend_from_slice(b"\r\n");
            self.dirty = true;
            return;
        }
        let entries: Vec<Vec<u8>> = matches
            .listed()
            .into_iter()
            .map(|entry| complete::printable(entry, matches.filenames))
            .collect();
        let lines = complete::layout(&entries, cx.cols);
        let mut pager = Pager {
            lines,
            next: 0,
            asking: false,
        };
        if entries.len() >= complete::QUERY_ITEMS {
            cx.out.extend_from_slice(format!("Display all {} possibilities? (y or n)", entries.len()).as_bytes());
            pager.asking = true;
            self.pager = Some(pager);
            return;
        }
        self.show_page(pager, cx, false);
    }

    /// Prints listing lines until the screen is full (then `--More--`) or the list ends.
    fn show_page(&mut self, mut pager: Pager, cx: &mut Context<'_>, one_line: bool) {
        let page = if one_line { 1 } else { cx.rows.saturating_sub(1).max(1) };
        let mut printed = 0;
        while pager.next < pager.lines.len() && printed < page {
            cx.out.extend_from_slice(&pager.lines[pager.next]);
            cx.out.extend_from_slice(b"\r\n");
            pager.next += 1;
            printed += 1;
        }
        if pager.next < pager.lines.len() {
            cx.out.extend_from_slice(b"--More--");
            self.pager = Some(pager);
            return;
        }
        self.display.on_new_line();
        self.dirty = true;
    }

    /// Handles a key while the match listing waits for an answer.
    fn page(&mut self, key: Key, cx: &mut Context<'_>) {
        let pager = self.pager.take().expect("pager active");
        if pager.asking {
            match key {
                Key::Char('y' | 'Y' | ' ') => {
                    cx.out.extend_from_slice(b"\r\n");
                    let pager = Pager { asking: false, ..pager };
                    self.show_page(pager, cx, false);
                }
                Key::Char('n' | 'N') | Key::Control(0x7f) | Key::Control(0x07) => {
                    if matches!(key, Key::Control(0x07)) {
                        *cx.bell = true;
                    }
                    cx.out.extend_from_slice(b"\r\n");
                    self.display.on_new_line();
                    self.dirty = true;
                }
                _ => {
                    *cx.bell = true;
                    self.pager = Some(pager);
                }
            }
            return;
        }
        // Erase the `--More--` marker before continuing or stopping.
        cx.out.extend_from_slice(b"\r\x1b[K");
        match key {
            Key::Char(' ' | 'y' | 'Y') => self.show_page(pager, cx, false),
            Key::Control(0x0d | 0x0a) => self.show_page(pager, cx, true),
            Key::Char('q' | 'Q' | 'n' | 'N') | Key::Control(0x07) => {
                self.display.on_new_line();
                self.dirty = true;
            }
            _ => {
                *cx.bell = true;
                cx.out.extend_from_slice(b"--More--");
                self.pager = Some(pager);
            }
        }
    }

    /// Returns whether the editor waits for the answer to a listing question.
    pub fn is_paging(&self) -> bool {
        self.pager.is_some()
    }
}

/// The case conversions of the `*-word` commands.
#[derive(Clone, Copy, Debug)]
enum CaseChange {
    Upper,
    Lower,
    Capitalize,
}

/// Appends the bytes a key stands for when inserted literally.
fn push_key_bytes(key: &Key, out: &mut Vec<u8>) {
    match key {
        Key::Char(ch) => {
            let mut utf8 = [0u8; 4];
            out.extend_from_slice(ch.encode_utf8(&mut utf8).as_bytes());
        }
        Key::Byte(byte) | Key::Control(byte) => out.push(*byte),
        Key::Meta(inner) => {
            out.push(0x1b);
            push_key_bytes(inner, out);
        }
        _ => {}
    }
}

/// The prompt GNU shows during an incremental search.
fn search_prompt(search: &Search) -> Vec<u8> {
    let mut label = Vec::new();
    if search.failed {
        label.extend_from_slice(b"(failed ");
        label.extend_from_slice(if search.reverse { b"reverse-i-search)`" } else { b"i-search)`" });
    } else {
        label.extend_from_slice(if search.reverse { b"(reverse-i-search)`" } else { b"(i-search)`" });
    }
    label.extend_from_slice(&search.query);
    label.extend_from_slice(b"': ");
    label
}

/// The line and cursor an incremental search shows: the current match.
fn search_view(search: &Search, cx: &Context<'_>) -> (Vec<u8>, usize) {
    let (index, offset) = search.found;
    let line = search_line(search, cx, index);
    let offset = offset.min(line.len());
    (line, offset)
}

/// Returns the text of search line `index` (history entries, then the edited line).
fn search_line(search: &Search, cx: &Context<'_>, index: usize) -> Vec<u8> {
    if Some(index) == search.saved_index || index >= cx.history.len() {
        search.saved_line.clone()
    } else {
        cx.history.get(index).unwrap_or_default().to_vec()
    }
}

/// Finds the next match of the search query from `from`. `same_place` lets the
/// current match stand when it still matches (the query grew); otherwise the search
/// moves past it.
fn search_step(search: &mut Search, cx: &Context<'_>, from: (usize, usize), same_place: bool) {
    let total = cx.history.len() + 1;
    let (mut index, offset) = from;
    let query = search.query.clone();
    let mut first = true;
    loop {
        let line = search_line(search, cx, index);
        let hit = if search.reverse {
            let limit = if first {
                if same_place { offset.min(line.len()) } else { offset.saturating_sub(1).min(line.len()) }
            } else {
                line.len()
            };
            let skip_current = first && !same_place && offset == 0;
            if skip_current {
                None
            } else {
                (0..=limit).rev().find(|&at| line[at..].starts_with(&query))
            }
        } else {
            let start = if first {
                if same_place { offset } else { offset + 1 }
            } else {
                0
            };
            (start.min(line.len() + 1)..=line.len()).find(|&at| at <= line.len() && line[at..].starts_with(&query))
        };
        if let Some(at) = hit {
            search.found = (index, at);
            search.failed = false;
            return;
        }
        first = false;
        if search.reverse {
            if index == 0 {
                break;
            }
            index -= 1;
        } else {
            index += 1;
            if index >= total {
                break;
            }
        }
    }
    search.failed = true;
}

#[cfg(test)]
mod tests;
