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
//! - History follows GNU Readline 8.3's `misc.c`: leaving an edited history line
//!   stores the edit and its undo list in that entry, and the end of a line gives the
//!   entry it was edited on back its original text (`readline_common_teardown`).
//! - Undo follows GNU's undo list (`crate::undo`): one step per change, single typed
//!   bytes joining the insertion before them, and the point placed where GNU's inverse
//!   operations leave it. Undoing on a history entry updates that entry, as
//!   `rl_do_undo` does.
//! - Unsupported GNU features (numeric arguments, keyboard macros, vi mode, inputrc)
//!   have no binding; their keys ring the bell or do nothing, as unbound keys do.


use crate::complete::{self, Matches};
use crate::history::History;
use crate::keys::{Decoder, Key};
use crate::render::{Display, Prompt};
use crate::text;
use crate::undo::{self, UndoList};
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
    HistorySearch,
}

/// State of `history-search-backward` / `-forward`: GNU's `_rl_history_search_pos`,
/// `_rl_history_search_len` (`anchor`, the cursor when the series started),
/// `history_search_string` (`prefix`, the text before that cursor as a C string, so it
/// stops at a NUL) and `prev_line_found`.
#[derive(Clone, Debug, Default)]
struct HistorySearch {
    pos: usize,
    anchor: usize,
    prefix: Vec<u8>,
    prev_found: Option<Vec<u8>>,
}

/// State of an incremental history search: GNU's `_rl_search_cxt` as `isearch.c` uses
/// it. While the search runs, the line shows the current match (`rl_replace_line`).
#[derive(Clone, Debug)]
struct Search {
    reverse: bool,
    /// The last pass found nothing (`SF_FAILED`), shown as `(failed ...)`.
    failed: bool,
    query: Vec<u8>,
    /// The history entries, then the line being typed (`cxt->lines`): the saved typed
    /// line while an entry is shown, otherwise the line when the search started.
    lines: Vec<Vec<u8>>,
    /// `save_line`, `save_point` and `save_mark`: where the search started.
    save_line: usize,
    save_point: usize,
    save_mark: usize,
    /// `history_pos`: the line the search is on.
    history_pos: usize,
    /// `sline`, `sline_len` and `sline_index`: the text being scanned, its length as a
    /// C string (`strlen`) and the position in it, which GNU lets reach -1 and keeps on
    /// the last line scanned after a failed pass. The first `sline` is the whole line
    /// being edited (GNU scans `rl_line_buffer` itself), so a match at the cursor can
    /// see bytes after a NUL that `sline_len` stops before.
    sline: Vec<u8>,
    sline_len: isize,
    sline_index: isize,
    /// `last_found_line` and `prev_line_found`: the line of the last match and its text.
    last_found_line: usize,
    prev_line_found: Option<Vec<u8>>,
    /// The next key is added to the query literally (`C-q` / `C-v`).
    quoted: bool,
}

/// What GNU keeps from one line to the next: the kill ring and the string of the last
/// incremental search (`last_isearch_string`).
#[derive(Clone, Debug, Default)]
pub struct Carried {
    pub kill_ring: Vec<Vec<u8>>,
    pub last_search: Option<Vec<u8>>,
}

/// What a key does in an incremental search, GNU's `_rl_isearch_dispatch` opcodes.
enum SearchOp {
    /// Search again in the current direction (`-1`).
    Again,
    /// Switch direction (`-2`).
    Switch,
    /// Remove the last character of the query (`-3`).
    Rubout,
    /// Put the line back and stop (`-4`).
    Abort,
    /// Add the word after the match to the query (`-5`, `C-w`).
    Word,
    /// Add the rest of the line after the match to the query (`-6`, `C-y`).
    Rest,
    /// Add the next key to the query (`-8`).
    Quote,
    /// Add these bytes to the query.
    Add(Vec<u8>),
    /// End the search; the key is consumed (`isearch-terminators`: a lone ESC and
    /// `C-j`).
    Terminate,
    /// End the search, then run the key as a command.
    Execute,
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
    /// GNU's `_rl_saved_line_for_history`: the line being typed and its undo list,
    /// kept while history entries are shown.
    saved_line: Option<(Vec<u8>, UndoList)>,
    /// GNU's `rl_undo_list` for the line shown: empty until the line changes, or the
    /// list a history entry was stored with.
    undo: UndoList,
    kill_ring: Vec<Vec<u8>>,
    /// The string of the last incremental search, reused by `C-r` / `C-s` on an empty
    /// query.
    last_search: Option<Vec<u8>>,
    /// Ring index and range of the last yank, for `yank-pop`.
    yank: Option<(usize, usize, usize)>,
    /// How many entries repeated `yank-last-arg` skips, and whether its last insertion
    /// is undone before the next one (GNU's `history_skip` and `undo_needed`).
    last_arg_skip: usize,
    last_arg_inserted: bool,
    history_search: HistorySearch,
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
    /// Bells to ring, one per GNU `rl_ding` call (written to stderr like GNU's).
    pub bell: &'a mut u32,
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
            saved_line: None,
            undo: None,
            kill_ring: Vec::new(),
            last_search: None,
            yank: None,
            last_arg_skip: 0,
            last_arg_inserted: false,
            history_search: HistorySearch::default(),
            last: Last::Other,
            prefix: Prefix::None,
            search: None,
            pager: None,
            overwrite: false,
            completion_changed_buffer: false,
            last_completion_failed: false,
        }
    }

    /// Returns whether a lone Escape waiting in `decoder` must be settled by time: an
    /// incremental search ends at an Escape nothing follows within GNU's keyboard
    /// timeout (`_rl_input_available`), and runs the key after one that something does.
    pub fn waits_after_escape(&self, decoder: &Decoder) -> bool {
        self.search.is_some() && decoder.pending_escape()
    }

    /// Hands the program-wide state GNU keeps between lines to this line.
    pub fn set_carried(&mut self, carried: Carried) {
        self.kill_ring = carried.kill_ring;
        self.last_search = carried.last_search;
    }

    /// Takes that state back when the line ends.
    pub fn take_carried(&mut self) -> Carried {
        Carried { kill_ring: std::mem::take(&mut self.kill_ring), last_search: self.last_search.take() }
    }

    /// Reacts to the end of the input stream like GNU: an empty line is end of file,
    /// anything else is accepted.
    pub fn end_of_input(&mut self, cx: &mut Context<'_>) -> Outcome {
        self.pager = None;
        // GNU's dispatcher fails the search on end of input without `_rl_isearch_fini`:
        // the line shown stays and the history position does not move.
        self.search = None;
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
            let point = cx.vars.clamped_point();
            self.display.refresh(cx.out, &prompt, &cx.vars.line, point, cx.cols);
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
                let mut last = Last::Other;
                let outcome = self.ctrl_x(key, cx, &mut last);
                self.last = last;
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
            Key::Left => self.backward_char(cx),
            Key::Right => self.forward_char(cx),
            Key::WordLeft => self.move_to(text::backward_word(&cx.vars.line, cx.vars.point), cx),
            Key::WordRight => self.move_to(text::forward_word(&cx.vars.line, cx.vars.point), cx),
            Key::Home => self.move_to(0, cx),
            Key::End => self.move_to(cx.vars.line.len(), cx),
            Key::Delete => self.delete_char(cx),
            Key::CtrlDelete => {
                let point = cx.vars.point;
                let end = text::forward_word(&cx.vars.line, point);
                self.kill_command(cx, point, end, false, last);
            }
            Key::Insert => self.overwrite = !self.overwrite,
            Key::PageUp => self.history_search(-1, cx, last),
            Key::PageDown => self.history_search(1, cx, last),
            Key::Unknown | Key::PasteEnd => {}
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
            0x02 => self.backward_char(cx),
            0x04 => {
                if cx.vars.line.is_empty() {
                    return Outcome::Eof;
                }
                self.delete_char(cx);
            }
            0x05 => self.move_to(cx.vars.line.len(), cx),
            0x06 => self.forward_char(cx),
            0x07 => *cx.bell += 1,
            0x08 | 0x7f => self.backward_delete_char(cx),
            0x09 => return self.complete(cx, last),
            0x0a | 0x0d => return self.accept(cx),
            0x0b => self.kill_command(cx, point, cx.vars.line.len(), false, last),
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
            // `unix-line-discard` and `unix-word-rubout` ring at the start of the line.
            0x15 if point == 0 => *cx.bell += 1,
            0x15 => self.kill_command(cx, 0, point, true, last),
            0x17 if point == 0 => *cx.bell += 1,
            0x17 => {
                let start = text::backward_unix_word(&cx.vars.line, point);
                self.kill_command(cx, start, point, true, last);
            }
            0x18 => {
                // A prefix is not a command: the command class carries over to the key
                // after it, so `C-x Rubout` after a kill appends to it as in GNU.
                self.prefix = Prefix::CtrlX;
                *last = self.last;
            }
            0x19 => {
                self.yank(cx);
                *last = Last::Yank;
            }
            0x1d => self.prefix = Prefix::CharSearch { backward: false },
            0x1f => self.undo(cx),
            // Unbound (`C-^`, and `C-c`, `C-z`, `C-\` when they are not signals): GNU
            // rings.
            _ => *cx.bell += 1,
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
                    self.kill_command(cx, point, end, false, last);
                }
                'u' => self.change_case(cx, CaseChange::Upper),
                'l' => self.change_case(cx, CaseChange::Lower),
                'c' => self.change_case(cx, CaseChange::Capitalize),
                't' => self.transpose_words(cx),
                'y' => {
                    if self.last == Last::Yank && self.yank_pop(cx) {
                        *last = Last::Yank;
                    } else {
                        *cx.bell += 1;
                    }
                }
                'r' => self.revert_line(cx),
                '<' => self.beginning_of_history(cx),
                '>' => self.end_of_history(cx),
                '?' | '=' => return self.request(What::List, cx, last),
                '*' => return self.request(What::InsertAll, cx, last),
                '\\' => self.delete_horizontal_space(cx),
                '&' | '~' => self.tilde_expand(cx),
                // `digit-argument`: there are no numeric arguments, so the key does
                // nothing (GNU does not ring for it).
                '0'..='9' | '-' => {}
                '.' | '_' => {
                    self.yank_last_arg(cx);
                    *last = Last::YankLastArg;
                }
                ' ' => cx.vars.mark = point,
                '#' => {
                    self.inserting(0, 1, cx);
                    cx.vars.line.insert(0, b'#');
                    cx.vars.point = 0;
                    return self.accept(cx);
                }
                _ => *cx.bell += 1,
            },
            Key::Control(0x7f) | Key::Control(0x08) => {
                let start = text::backward_word(&cx.vars.line, point);
                self.kill_command(cx, start, point, true, last);
            }
            Key::Control(0x09) => self.self_insert(b"\t", cx),
            // `vi-editing-mode`: there is no vi mode, so the line stays in emacs mode.
            Key::Control(0x0a) | Key::Control(0x0d) => {}
            Key::Control(0x0c) => {
                // `clear-display`: the screen and the scrollback, then the line.
                cx.out.extend_from_slice(b"\x1b[H\x1b[2J\x1b[3J");
                self.display.on_new_line();
                self.dirty = true;
            }
            Key::Control(0x12) => self.revert_line(cx),
            Key::Control(0x19) => self.yank_nth_arg(cx),
            Key::Control(0x1b) => return self.complete(cx, last),
            Key::Control(0x1d) => self.prefix = Prefix::CharSearch { backward: true },
            Key::Left | Key::WordLeft => self.move_to(text::backward_word(&cx.vars.line, point), cx),
            Key::Right | Key::WordRight => self.move_to(text::forward_word(&cx.vars.line, point), cx),
            // Unbound, `abort` (`M-C-g`) included: GNU rings.
            _ => *cx.bell += 1,
        }
        Outcome::Continue
    }

    /// Runs the command bound to `C-x` + `key`.
    fn ctrl_x(&mut self, key: Key, cx: &mut Context<'_>, last: &mut Last) -> Outcome {
        match key {
            Key::Control(0x15) => self.undo(cx),
            Key::Control(0x18) => {
                let point = cx.vars.point;
                cx.vars.point = cx.vars.mark.min(cx.vars.line.len());
                cx.vars.mark = point;
                self.dirty = true;
            }
            Key::Control(0x7f) => {
                // `backward-kill-line`.
                let point = cx.vars.point;
                if point == 0 {
                    *cx.bell += 1;
                } else {
                    self.kill_command(cx, 0, point, true, last);
                }
            }
            // `re-read-init-file` and the keyboard macro keys: there is no init file
            // and there are no macros, so they do nothing (GNU does not ring for them).
            Key::Control(0x12) => {}
            Key::Char(ch) if matches!(ch.to_ascii_lowercase(), '(' | ')' | 'e') => {}
            // Unbound, `abort` (`C-x C-g`) included: GNU rings.
            _ => *cx.bell += 1,
        }
        Outcome::Continue
    }

    /// `forward-char` (C-f, Right): moves one character right, or rings at the end of
    /// the line as GNU's `rl_forward_char` does in emacs mode.
    fn forward_char(&mut self, cx: &mut Context<'_>) {
        let point = cx.vars.point;
        if point >= cx.vars.line.len() {
            *cx.bell += 1;
        } else {
            self.move_to(text::next_char(&cx.vars.line, point), cx);
        }
    }

    /// `backward-char` (C-b, Left): moves one character left, or rings at the start of
    /// the line as GNU's `rl_backward_char` does.
    fn backward_char(&mut self, cx: &mut Context<'_>) {
        let point = cx.vars.point;
        if point == 0 {
            *cx.bell += 1;
        } else {
            self.move_to(text::prev_char(&cx.vars.line, point), cx);
        }
    }

    /// Moves the cursor.
    fn move_to(&mut self, point: usize, cx: &mut Context<'_>) {
        if point != cx.vars.point {
            cx.vars.point = point;
            self.dirty = true;
        }
    }

    /// Records a change about to be made, whose undo leaves the point at `undo_point`
    /// (see `crate::undo`).
    fn changing(&mut self, undo_point: usize, cx: &mut Context<'_>) {
        undo::record(&mut self.undo, &cx.vars.line, undo_point);
        self.dirty = true;
    }

    /// Records inserting `len` bytes at `at`, which may join the insertion before it.
    fn inserting(&mut self, at: usize, len: usize, cx: &mut Context<'_>) {
        undo::record_insert(&mut self.undo, &cx.vars.line, at, len);
        self.dirty = true;
    }

    /// Inserts `bytes` at the cursor (or over it in overwrite mode).
    fn self_insert(&mut self, bytes: &[u8], cx: &mut Context<'_>) {
        let point = cx.vars.point;
        if self.overwrite {
            // GNU's `_rl_overwrite_char`: a group that inserts, then deletes what follows.
            self.changing(point, cx);
            let next = if point < cx.vars.line.len() { text::next_char(&cx.vars.line, point) } else { point };
            cx.vars.line.splice(point..next, bytes.iter().copied());
        } else {
            self.inserting(point, bytes.len(), cx);
            cx.vars.line.splice(point..point, bytes.iter().copied());
        }
        cx.vars.point = point + bytes.len();
    }

    /// Inserts `bytes` as one unit (yank, paste, completion), as GNU's `rl_insert_text`,
    /// which takes a C string: the text stops at its first NUL byte, and an empty text
    /// changes nothing (no undo record either).
    pub fn insert_text(&mut self, bytes: &[u8], cx: &mut Context<'_>) {
        let bytes = crate::history::c_string(bytes);
        if bytes.is_empty() {
            return;
        }
        let point = cx.vars.point;
        self.inserting(point, bytes.len(), cx);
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
        if let Some(mut search) = self.search.take() {
            // GNU's paste opcode (`-7`): the text joins the query.
            search.query.extend_from_slice(&pasted);
            self.dirty = true;
            self.search_pass(&mut search, cx);
            self.search = Some(search);
            return;
        }
        cx.vars.mark = cx.vars.point;
        self.insert_text(&pasted, cx);
        self.last = Last::Other;
    }

    /// Replaces `start..end` with `bytes` as one undo group and leaves the cursor after
    /// them; undoing the group leaves the point at `undo_point`, where GNU's inverse of
    /// the command's first change puts it.
    fn replace(&mut self, start: usize, end: usize, bytes: &[u8], undo_point: usize, cx: &mut Context<'_>) {
        self.changing(undo_point, cx);
        cx.vars.line.splice(start..end, bytes.iter().copied());
        cx.vars.point = start + bytes.len();
    }

    /// `quoted-insert`: inserts the next key literally, except a NUL byte, which GNU's
    /// `_rl_insert_char` drops (`insert_text` stops at it).
    fn quoted_insert(&mut self, key: Key, cx: &mut Context<'_>) {
        let mut bytes = Vec::new();
        push_key_bytes(&key, &mut bytes);
        self.insert_text(&bytes, cx);
    }

    /// `delete-char`: deletes the character under the cursor, or rings the bell at the
    /// end of the line.
    fn delete_char(&mut self, cx: &mut Context<'_>) {
        let point = cx.vars.point;
        if point >= cx.vars.line.len() {
            *cx.bell += 1;
            return;
        }
        let next = text::next_char(&cx.vars.line, point);
        self.changing(next, cx);
        cx.vars.line.drain(point..next);
    }

    /// `backward-delete-char`.
    fn backward_delete_char(&mut self, cx: &mut Context<'_>) {
        let point = cx.vars.point;
        if point == 0 {
            *cx.bell += 1;
            return;
        }
        self.changing(point, cx);
        let prev = text::prev_char(&cx.vars.line, point);
        cx.vars.line.drain(prev..point);
        cx.vars.point = prev;
    }

    /// Ends a kill command as GNU's do: `start..end` goes to the kill ring when it is not
    /// empty, the command counts as a kill only then (GNU's commands skip
    /// `rl_kill_text` for an empty range, and the command loop clears
    /// `_rl_last_command_was_kill` when it was not called), and the mark goes to the
    /// cursor as in emacs mode.
    fn kill_command(&mut self, cx: &mut Context<'_>, start: usize, end: usize, backward: bool, last: &mut Last) {
        if self.kill(cx, start, end, backward) {
            *last = Last::Kill;
        }
        cx.vars.mark = cx.vars.point;
    }

    /// Kills `start..end` into the kill ring; consecutive kills append (forward) or
    /// prepend (`backward`) to the same entry. Returns whether anything was killed.
    /// Entries are C strings, as GNU's `rl_copy_text` (`strncpy`) and
    /// `_rl_copy_to_kill_ring` (`strcpy` / `strcat`) build them: the killed text joins
    /// the ring up to its first NUL byte.
    fn kill(&mut self, cx: &mut Context<'_>, start: usize, end: usize, backward: bool) -> bool {
        if start >= end {
            return false;
        }
        self.changing(end, cx);
        let removed: Vec<u8> = cx.vars.line.drain(start..end).collect();
        let killed = crate::history::c_string(&removed).to_vec();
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
        true
    }

    /// `yank`: inserts the most recent kill.
    fn yank(&mut self, cx: &mut Context<'_>) {
        let Some(text) = self.kill_ring.last().cloned() else {
            *cx.bell += 1;
            return;
        };
        let start = cx.vars.point;
        cx.vars.mark = start;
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
        // GNU deletes the last yank and yanks the older kill: two undo steps.
        self.changing(end, cx);
        cx.vars.line.drain(start..end);
        cx.vars.point = start;
        cx.vars.mark = start;
        self.insert_text(&text, cx);
        self.yank = Some((index, start, cx.vars.point));
        true
    }

    /// `yank-last-arg`: inserts the last word of the previous history entry (GNU's
    /// `history_tokenize` words, see `crate::history::tokenize`); repeated,
    /// undoes that insertion and inserts the last word of the entry before, as GNU's
    /// `rl_yank_last_arg` does. A missing entry or word rings the bell.
    fn yank_last_arg(&mut self, cx: &mut Context<'_>) {
        if self.last == Last::YankLastArg {
            if self.last_arg_inserted {
                self.undo_step(cx);
            }
            self.last_arg_skip += 1;
        } else {
            self.last_arg_skip = 0;
        }
        self.last_arg_inserted = false;
        let word = cx
            .history
            .offset()
            .checked_sub(self.last_arg_skip + 1)
            .and_then(|entry| cx.history.get(entry))
            .and_then(|line| crate::history::tokenize(line).last().map(|word| word.to_vec()));
        let Some(word) = word else {
            *cx.bell += 1;
            return;
        };
        let point = cx.vars.point;
        cx.vars.mark = point;
        self.replace(point, point, &word, point, cx);
        self.last_arg_inserted = true;
    }

    /// `yank-nth-arg` (`M-C-y`) without a numeric argument: inserts the first argument
    /// (shell word 1) of the entry before the history position, as GNU's
    /// `rl_yank_nth_arg_internal` does; a missing entry or word rings the bell.
    fn yank_nth_arg(&mut self, cx: &mut Context<'_>) {
        let word = cx
            .history
            .offset()
            .checked_sub(1)
            .and_then(|entry| cx.history.get(entry))
            .and_then(|line| crate::history::tokenize(line).get(1).map(|word| word.to_vec()));
        let Some(word) = word.filter(|word| !word.is_empty()) else {
            *cx.bell += 1;
            return;
        };
        let point = cx.vars.point;
        cx.vars.mark = point;
        self.replace(point, point, &word, point, cx);
    }

    /// `tilde-expand` (`M-&`, `M-~`), GNU's `rl_tilde_expand`: the word around the
    /// cursor, from the last space before it, is expanded when it starts with `~`.
    fn tilde_expand(&mut self, cx: &mut Context<'_>) {
        let line = &cx.vars.line;
        // A `~` just before the cursor starts the word; otherwise the word starts after
        // the last blank before the cursor.
        let mut start = cx.vars.point;
        if start > 0 && line[start - 1] == b'~' {
            start -= 1;
        } else {
            while start > 0 && !is_blank(line[start - 1]) {
                start -= 1;
            }
        }
        if line.get(start) != Some(&b'~') {
            return;
        }
        let mut end = start + 1;
        while end < line.len() && !is_blank(line[end]) {
            end += 1;
        }
        let expanded = complete::tilde_expand(&line[start..end]);
        // GNU's `_rl_replace_text`: the word is deleted, then the expansion inserted.
        self.replace(start, end, &expanded, end, cx);
    }

    /// `transpose-chars`.
    fn transpose_chars(&mut self, cx: &mut Context<'_>) {
        let line = &cx.vars.line;
        let mut point = cx.vars.point;
        if point == 0 || line.len() < 2 || text::next_char(line, 0) >= line.len() {
            *cx.bell += 1;
            return;
        }
        if point >= line.len() {
            point = text::prev_char(line, point);
        }
        let first = text::prev_char(line, point);
        let second_end = text::next_char(line, point);
        let mut swapped = cx.vars.line[point..second_end].to_vec();
        swapped.extend_from_slice(&cx.vars.line[first..point]);
        // GNU deletes the character before the cursor first, then inserts it after.
        self.replace(first, second_end, &swapped, point, cx);
    }

    /// `transpose-words`: swaps the words around the cursor, GNU's algorithm.
    fn transpose_words(&mut self, cx: &mut Context<'_>) {
        let line = cx.vars.line.clone();
        let w2_end = text::forward_word(&line, cx.vars.point);
        let w2_beg = text::backward_word(&line, w2_end);
        let w1_beg = text::backward_word(&line, w2_beg);
        let w1_end = text::forward_word(&line, w1_beg);
        if w1_beg == w2_beg || w2_beg < w1_end {
            *cx.bell += 1;
            return;
        }
        let mut swapped = line[w2_beg..w2_end].to_vec();
        swapped.extend_from_slice(&line[w1_end..w2_beg]);
        swapped.extend_from_slice(&line[w1_beg..w1_end]);
        // GNU replaces the second word first.
        self.replace(w1_beg, w2_end, &swapped, w2_end, cx);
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
        self.replace(start, end, &converted, end, cx);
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
            self.replace(start, end, &[], end, cx);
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
            None => *cx.bell += 1,
        }
    }

    /// `undo`: undoes the last change, or rings when there is none.
    fn undo(&mut self, cx: &mut Context<'_>) {
        if !self.undo_step(cx) {
            *cx.bell += 1;
        }
    }

    /// GNU's `rl_do_undo`: undoes the newest step and returns whether there was one. The
    /// history entry under the position gets the undone line when it held that step,
    /// and every entry or saved line holding it is moved to the rest of the list.
    fn undo_step(&mut self, cx: &mut Context<'_>) -> bool {
        let Some(step) = self.undo.take() else {
            return false;
        };
        let (line, point) = step.undone();
        cx.vars.line = line.to_vec();
        cx.vars.point = point.min(cx.vars.line.len());
        self.undo = step.next().clone();
        let offset = cx.history.offset();
        if cx.history.data(offset).is_some_and(|data| undo::starts_with(data, &step)) {
            cx.history.replace(offset, &cx.vars.line, self.undo.clone());
        }
        cx.history.relink(&step, &self.undo);
        if let Some((_, saved)) = &mut self.saved_line {
            if undo::starts_with(saved, &step) {
                *saved = self.undo.clone();
            }
        }
        self.dirty = true;
        true
    }

    /// `revert-line`: undoes every change, or rings when there is none (GNU's
    /// `rl_revert_line`).
    fn revert_line(&mut self, cx: &mut Context<'_>) {
        if self.undo.is_none() {
            *cx.bell += 1;
            return;
        }
        while self.undo_step(cx) {}
    }

    /// `accept-line`: returns the line. History entries changed by moving away from
    /// them keep their new text: GNU's `revert-all-at-newline` is off by default.
    fn accept(&mut self, cx: &mut Context<'_>) -> Outcome {
        cx.vars.done = 1;
        Outcome::Accept
    }

    /// GNU's `readline_common_teardown`, when the line ends: if it was edited on a
    /// history entry, that entry gets back its original text (the line itself is still
    /// the result), and the undo list goes away.
    pub fn teardown(&mut self, cx: &mut Context<'_>) {
        let offset = cx.history.offset();
        if cx.history.get(offset).is_some() && self.undo.is_some() {
            let line = cx.vars.line.clone();
            let point = cx.vars.point;
            while self.undo_step(cx) {}
            cx.history.replace(offset, &cx.vars.line, None);
            cx.vars.line = line;
            cx.vars.point = point;
        }
        self.undo = None;
    }

    /// GNU's `_rl_maybe_replace_line`: when the line shown is not the history entry at
    /// the position as stored (their undo lists differ: the line was edited, or a
    /// completion callback moved entries under it), the line and its undo list are
    /// stored into that entry. `clear_undo` then starts the line without an undo list.
    fn maybe_replace_line(&mut self, clear_undo: bool, cx: &mut Context<'_>) {
        let offset = cx.history.offset();
        let Some(data) = cx.history.data(offset) else {
            return;
        };
        if undo::same(data, &self.undo) {
            return;
        }
        cx.history.replace(offset, &cx.vars.line, self.undo.clone());
        if let Some((_, saved)) = &mut self.saved_line {
            if undo::same(saved, &self.undo) {
                *saved = None;
            }
        }
        if clear_undo {
            self.undo = None;
        }
    }

    /// GNU's `rl_maybe_save_line`: keeps the line being typed while history is shown.
    fn maybe_save_line(&mut self, cx: &Context<'_>) {
        if self.saved_line.is_none() {
            self.saved_line = Some((cx.vars.line.clone(), self.undo.clone()));
        }
    }

    /// GNU's `rl_maybe_unsave_line`: puts the line being typed back, or rings when none
    /// was kept.
    fn maybe_unsave_line(&mut self, cx: &mut Context<'_>) {
        match self.saved_line.take() {
            Some((line, undo)) => {
                cx.vars.line = line;
                cx.vars.point = cx.vars.line.len();
                self.undo = undo;
                self.dirty = true;
            }
            None => *cx.bell += 1,
        }
    }

    /// GNU's `rl_replace_from_history`: shows entry `index` with its undo list.
    fn replace_from_history(&mut self, index: usize, cx: &mut Context<'_>) {
        cx.vars.line = cx.history.get(index).unwrap_or_default().to_vec();
        cx.vars.point = cx.vars.line.len();
        cx.vars.mark = 0;
        self.undo = cx.history.data(index).cloned().flatten();
        self.dirty = true;
    }

    /// GNU's `rl_get_previous_history`: moves `count` entries back (stopping at the
    /// first), storing an edited line into the entry it leaves. It does nothing while
    /// no entry was ever added (`history_list()` is NULL), and rings when there is no
    /// earlier entry.
    fn previous_history_count(&mut self, count: usize, cx: &mut Context<'_>) {
        if count == 0 || !cx.history.allocated() {
            return;
        }
        let had_saved_line = self.saved_line.is_some();
        self.maybe_save_line(cx);
        self.maybe_replace_line(true, cx);
        let mut found = None;
        for _ in 0..count {
            match cx.history.previous() {
                Some(index) => found = Some(index),
                None => break,
            }
        }
        match found {
            Some(index) => self.replace_from_history(index, cx),
            None => {
                *cx.bell += 1;
                if !had_saved_line {
                    self.saved_line = None;
                }
            }
        }
    }

    /// GNU's `rl_get_next_history`: moves `count` entries forward, storing an edited
    /// line into the entry it leaves; past the last entry the line being typed comes
    /// back, and the bell rings when there is none.
    fn next_history_count(&mut self, count: usize, cx: &mut Context<'_>) {
        if count == 0 {
            return;
        }
        self.maybe_replace_line(true, cx);
        let mut found = None;
        for _ in 0..count {
            found = cx.history.next();
            if found.is_none() {
                break;
            }
        }
        match found {
            Some(index) => self.replace_from_history(index, cx),
            None => self.maybe_unsave_line(cx),
        }
    }

    /// `history-search-backward` (Page Up, `dir` -1) and `history-search-forward` (Page
    /// Down, `dir` 1), GNU's `rl_history_search_internal` with an anchored search: the
    /// first of a series takes the text before the cursor as the prefix, and each one
    /// moves to the next entry in `dir` that starts with it, past an entry equal to the
    /// last one found, leaving the cursor where the series started and the mark at the
    /// end. Nothing found rings and keeps the line; a series started at the start of the
    /// line moves like Up / Down. As in GNU, the prefix is a C string, so a NUL before
    /// the cursor ends it (and one at the start finds nothing).
    fn history_search(&mut self, dir: isize, cx: &mut Context<'_>, last: &mut Last) {
        if self.last != Last::HistorySearch {
            let anchor = cx.vars.point;
            let prefix = crate::history::c_string(&cx.vars.line[..anchor]).to_vec();
            self.history_search = HistorySearch { pos: cx.history.offset(), anchor, prefix, prev_found: None };
        }
        *last = Last::HistorySearch;
        if self.history_search.anchor == 0 {
            if dir < 0 {
                self.previous_history(cx);
            } else {
                self.next_history(cx);
            }
            return;
        }
        let old = cx.history.offset();
        let mut found = None;
        let search = &mut self.history_search;
        while let Some(index) = history_prefix_search(cx.history, &search.prefix, search.pos as isize + dir, dir) {
            search.pos = index;
            found = Some(index);
            let line = cx.history.get(index).unwrap_or_default().to_vec();
            if search.prev_found.as_ref() == Some(&line) {
                continue;
            }
            search.prev_found = Some(line);
            break;
        }
        let anchor = search.anchor;
        match found {
            None => *cx.bell += 1,
            Some(index) if index < old => self.previous_history_count(old - index, cx),
            Some(index) => self.next_history_count(index - old, cx),
        }
        cx.vars.point = anchor.min(cx.vars.line.len());
        cx.vars.mark = cx.vars.line.len();
        self.dirty = true;
    }

    /// `previous-history`.
    fn previous_history(&mut self, cx: &mut Context<'_>) {
        self.previous_history_count(1, cx);
    }

    /// `next-history`.
    fn next_history(&mut self, cx: &mut Context<'_>) {
        self.next_history_count(1, cx);
    }

    /// `beginning-of-history`: GNU's `rl_get_previous_history` with one more step than
    /// the position, so it rings on the first entry.
    fn beginning_of_history(&mut self, cx: &mut Context<'_>) {
        self.previous_history_count(1 + cx.history.offset(), cx);
    }

    /// `end-of-history`: back to the line being typed, ringing when it is already shown
    /// (GNU's `rl_end_of_history`).
    fn end_of_history(&mut self, cx: &mut Context<'_>) {
        self.maybe_replace_line(false, cx);
        cx.history.start_using();
        self.maybe_unsave_line(cx);
    }

    /// Starts an incremental search (`C-r` / `C-s`), GNU's `_rl_isearch_init`: an edit
    /// of the history entry shown is stored into it first, so the search sees it and the
    /// end of the line keeps it.
    fn start_search(&mut self, reverse: bool, cx: &mut Context<'_>) {
        let save_line = cx.history.offset().min(cx.history.len());
        self.maybe_replace_line(true, cx);
        let mut lines: Vec<Vec<u8>> =
            (0..cx.history.len()).filter_map(|index| cx.history.get(index)).map(<[u8]>::to_vec).collect();
        let typed = self.saved_line.as_ref().map_or(&cx.vars.line, |(line, _)| line);
        lines.push(crate::history::c_string(typed).to_vec());
        self.search = Some(Search {
            reverse,
            failed: false,
            query: Vec::new(),
            lines,
            save_line,
            save_point: cx.vars.point,
            save_mark: cx.vars.mark,
            history_pos: save_line,
            sline: cx.vars.line.clone(),
            sline_len: crate::history::c_string(&cx.vars.line).len() as isize,
            sline_index: cx.vars.point as isize,
            last_found_line: save_line,
            prev_line_found: None,
            quoted: false,
        });
        self.dirty = true;
    }

    /// Handles a key while an incremental search is active, GNU's `_rl_isearch_dispatch`.
    fn search_key(&mut self, key: Key, cx: &mut Context<'_>) -> Outcome {
        let mut search = self.search.take().expect("search active");
        self.dirty = true;
        let op = if search.quoted {
            search.quoted = false;
            let mut bytes = Vec::new();
            push_key_bytes(&key, &mut bytes);
            SearchOp::Add(bytes)
        } else {
            search_op(&key, search.reverse)
        };
        match op {
            SearchOp::Again => {
                if search.query.is_empty() {
                    match &self.last_search {
                        Some(last) => search.query = last.clone(),
                        None => {
                            self.search = Some(search);
                            return Outcome::Continue;
                        }
                    }
                } else if search.reverse && search.sline_index >= 0 {
                    search.sline_index -= 1;
                } else if search.sline_index != search.sline_len {
                    search.sline_index += 1;
                } else {
                    *cx.bell += 1;
                }
            }
            SearchOp::Switch => search.reverse = !search.reverse,
            SearchOp::Rubout => {
                // GNU tests the empty query before and after: an empty one rings twice.
                if search.query.is_empty() {
                    *cx.bell += 1;
                } else {
                    let cut = text::prev_char(&search.query, search.query.len());
                    search.query.truncate(cut);
                }
                if search.query.is_empty() {
                    *cx.bell += 1;
                }
            }
            SearchOp::Abort => {
                cx.vars.line = search.lines[search.save_line].clone();
                cx.vars.point = search.save_point.min(cx.vars.line.len());
                cx.vars.mark = search.save_mark.min(cx.vars.line.len());
                return Outcome::Continue;
            }
            SearchOp::Word | SearchOp::Rest => {
                let line = &cx.vars.line;
                let start = cx.vars.point + search.query.len();
                let word = matches!(op, SearchOp::Word);
                if start >= line.len() || (word && !text::glyph_at(line, start).is_some_and(text::is_word_glyph)) {
                    *cx.bell += 1;
                } else {
                    let mut end = line.len();
                    if word {
                        end = text::next_char(line, start);
                        while end < line.len() && text::glyph_at(line, end).is_some_and(text::is_word_glyph) {
                            end = text::next_char(line, end);
                        }
                    }
                    search.query.extend_from_slice(&line[start..end]);
                }
            }
            SearchOp::Quote => {
                search.quoted = true;
                self.search = Some(search);
                return Outcome::Continue;
            }
            SearchOp::Add(bytes) => search.query.extend_from_slice(&bytes),
            SearchOp::Terminate => {
                self.end_search(search, cx);
                return Outcome::Continue;
            }
            SearchOp::Execute => {
                self.end_search(search, cx);
                return self.handle(key, cx);
            }
        }
        self.search_pass(&mut search, cx);
        self.search = Some(search);
        Outcome::Continue
    }

    /// The search loop of GNU's `_rl_isearch_dispatch`: scans the current line from the
    /// search position, then the next lines in the search direction, skipping lines equal
    /// to the last match and lines shorter than the query. A match is shown with the
    /// cursor on it; a failure rings and stays on the last match.
    fn search_pass(&mut self, search: &mut Search, cx: &mut Context<'_>) {
        search.failed = false;
        let mut found = false;
        let step: isize = if search.reverse { -1 } else { 1 };
        loop {
            if search.query.is_empty() {
                search.failed = true;
                break;
            }
            let query_len = search.query.len() as isize;
            let line_len = search.sline_len;
            let limit = line_len - query_len + 1;
            while if search.reverse { search.sline_index >= 0 } else { search.sline_index < limit } {
                let at = search.sline_index;
                if at >= 0 && c_streqn(&search.query, &search.sline, at as usize) {
                    found = true;
                    break;
                }
                search.sline_index += step;
                if search.sline_index < 0 || search.sline_index > line_len {
                    search.sline_index = 0;
                    break;
                }
            }
            if found {
                break;
            }
            loop {
                let next = search.history_pos as isize + step;
                if next < 0 || next >= search.lines.len() as isize {
                    search.failed = true;
                    break;
                }
                search.history_pos = next as usize;
                search.sline = search.lines[search.history_pos].clone();
                search.sline_len = search.sline.len() as isize;
                let copy = search.prev_line_found.as_ref() == Some(&search.sline);
                if !copy && search.sline_len >= query_len {
                    break;
                }
            }
            if search.failed {
                if search.sline_index < 0 || search.sline_index > search.sline_len {
                    search.sline_index = 0;
                }
                break;
            }
            search.sline_index = if search.reverse { search.sline_len - query_len } else { 0 };
        }
        if search.failed {
            *cx.bell += 1;
            search.history_pos = search.last_found_line;
            return;
        }
        let line = search.lines[search.history_pos].clone();
        search.prev_line_found = Some(line.clone());
        cx.vars.line = line;
        cx.vars.point = (search.sline_index.max(0) as usize).min(cx.vars.line.len());
        search.last_found_line = search.history_pos;
    }

    /// Ends a search like GNU's `_rl_isearch_fini`: the line before the search is put
    /// back, the history commands move from there to the line of the last match (storing
    /// an edit on the way), and the cursor goes to the search position, or for a search
    /// position before the line, back where it was (same line) or to the end.
    fn end_search(&mut self, search: Search, cx: &mut Context<'_>) {
        self.last_search = Some(search.query.clone());
        cx.vars.line = search.lines[search.save_line].clone();
        cx.vars.point = cx.vars.point.min(cx.vars.line.len());
        if search.last_found_line < search.save_line {
            self.previous_history_count(search.save_line - search.last_found_line, cx);
        } else {
            self.next_history_count(search.last_found_line - search.save_line, cx);
        }
        let point = if search.sline_index >= 0 {
            search.sline_index as usize
        } else {
            cx.vars.mark = search.save_mark;
            if search.last_found_line == search.save_line {
                search.save_point
            } else {
                cx.vars.line.len()
            }
        };
        cx.vars.point = point.min(cx.vars.line.len());
        cx.vars.mark = cx.vars.mark.min(cx.vars.line.len());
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
            *cx.bell += 1;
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
                    self.replace(request.start, cx.vars.point, &matches.replacement, cx.vars.point, cx);
                }
                if matches.is_ambiguous() {
                    *cx.bell += 1;
                } else {
                    self.append_to_match(&matches, nontrivial, cx);
                }
            }
            What::List => {
                if request.saved_last_failed && !matches.replacement.is_empty() && !matches.is_ambiguous() {
                    self.replace(request.start, cx.vars.point, &matches.replacement, cx.vars.point, cx);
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
                self.replace(request.start, cx.vars.point, &inserted, cx.vars.point, cx);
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
                        *cx.bell += 1;
                    }
                    cx.out.extend_from_slice(b"\r\n");
                    self.display.on_new_line();
                    self.dirty = true;
                }
                _ => {
                    *cx.bell += 1;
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
                *cx.bell += 1;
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
    // GNU's `rl_display_search` copies the query as a C string.
    label.extend_from_slice(crate::history::c_string(&search.query));
    label.extend_from_slice(b"': ");
    label
}

/// GNU's `STREQN (query, line + at, query.len())` on C strings: the bytes of `query`
/// match those of `line` from `at`, the line ending in a NUL, and the comparison stops
/// at a NUL both share. So a query typed with a quoted NUL matches where the line ends.
fn c_streqn(query: &[u8], line: &[u8], at: usize) -> bool {
    for (offset, &byte) in query.iter().enumerate() {
        if line.get(at + offset).copied().unwrap_or(0) != byte {
            return false;
        }
        if byte == 0 {
            return true;
        }
    }
    true
}

/// GNU's `noninc_search_from_pos` with an anchored `_hs_history_search`: the first entry
/// from `pos` on in direction `dir` (from the last entry, going back from past the end)
/// that starts with `prefix`; an empty prefix finds nothing.
fn history_prefix_search(history: &History, prefix: &[u8], pos: isize, dir: isize) -> Option<usize> {
    let len = history.len() as isize;
    if prefix.is_empty() || pos < 0 || pos > len || !history.allocated() || len == 0 || (pos >= len && dir > 0) {
        return None;
    }
    let mut index = if pos >= len { len - 1 } else { pos };
    while (0..len).contains(&index) {
        if history.get(index as usize).is_some_and(|line| line.starts_with(prefix)) {
            return Some(index as usize);
        }
        index += dir;
    }
    None
}

/// GNU's `whitespace()`: a space or a tab.
fn is_blank(byte: u8) -> bool {
    byte == b' ' || byte == b'\t'
}

/// Maps a key to its incremental-search opcode, as GNU's `_rl_isearch_dispatch` does
/// with the emacs keymap: the search commands, rubout, abort, `C-w`, `C-y` and the
/// quoting keys have opcodes; `C-j` and a lone ESC (`Control(0x1b)`, which the session
/// sends when nothing follows the Escape within GNU's keyboard timeout) end the search;
/// other control keys, Meta keys (an Escape something followed in time), stray bytes
/// and cursor keys end it and then run; characters join the query.
fn search_op(key: &Key, reverse: bool) -> SearchOp {
    match key {
        Key::Control(0x12) => if reverse { SearchOp::Again } else { SearchOp::Switch },
        Key::Control(0x13) => if reverse { SearchOp::Switch } else { SearchOp::Again },
        Key::Control(0x08) | Key::Control(0x7f) => SearchOp::Rubout,
        Key::Control(0x07) => SearchOp::Abort,
        Key::Control(0x17) => SearchOp::Word,
        Key::Control(0x19) => SearchOp::Rest,
        Key::Control(0x11) | Key::Control(0x16) => SearchOp::Quote,
        Key::Control(0x0a) | Key::Control(0x1b) => SearchOp::Terminate,
        Key::Char(ch) => {
            let mut utf8 = [0u8; 4];
            SearchOp::Add(ch.encode_utf8(&mut utf8).as_bytes().to_vec())
        }
        _ => SearchOp::Execute,
    }
}

#[cfg(test)]
mod tests;
