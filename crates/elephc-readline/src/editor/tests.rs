//! Purpose:
//! Unit tests of the emacs-mode editor: editing commands, kill ring, undo, history
//! navigation and search, and the completion protocol, driven by raw key bytes.
//!
//! Called from:
//! - `cargo test -p elephc-readline` through `crate::editor`'s test module.
//!
//! Key details:
//! - Keys go through the real `crate::keys::Decoder`, so the byte sequences are the
//!   ones a terminal sends. Expected behaviour was checked against PHP 8.5 linked with
//!   GNU Readline 8.3 on a pseudo-terminal.

use super::*;
use crate::keys::Decoder;

/// An editor with its own variables, history and output.
struct Harness {
    editor: Editor,
    decoder: Decoder,
    vars: Vars,
    history: History,
    out: Vec<u8>,
    bell: u32,
    completion: bool,
}

impl Harness {
    /// A fresh editor under the prompt `> ` with a PHP completion function registered.
    fn new() -> Self {
        Self {
            editor: Editor::new(b"> "),
            decoder: Decoder::new(),
            vars: Vars::default(),
            history: History::default(),
            out: Vec::new(),
            bell: 0,
            completion: true,
        }
    }

    /// A harness whose history holds `entries`, with the line starting after them as
    /// the session starts each line (`History::start_using`).
    fn with_history(entries: &[&str]) -> Self {
        let mut harness = Self::new();
        for entry in entries {
            harness.history.add(entry.as_bytes());
        }
        harness.history.start_using();
        harness
    }

    /// Feeds raw bytes and returns the outcome of every key that did not continue.
    fn type_bytes(&mut self, input: &[u8]) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        for &byte in input {
            let mut keys = Vec::new();
            self.decoder.feed(byte, &mut keys);
            for key in keys {
                let mut cx = Context {
                    vars: &mut self.vars,
                    history: &mut self.history,
                    out: &mut self.out,
                    bell: &mut self.bell,
                    cols: 80,
                    rows: 24,
                    has_completion_function: self.completion,
                };
                let outcome = self.editor.handle(key, &mut cx);
                if outcome != Outcome::Continue {
                    outcomes.push(outcome);
                }
            }
        }
        outcomes
    }

    /// Lets GNU's keyboard timeout pass with no input, as `Session::lone_search_escape`
    /// does: an Escape an incremental search is waiting on ends the search and is
    /// consumed.
    fn pause(&mut self) {
        if !self.editor.waits_after_escape(&self.decoder) {
            return;
        }
        self.decoder.take_escape();
        let mut cx = Context {
            vars: &mut self.vars,
            history: &mut self.history,
            out: &mut self.out,
            bell: &mut self.bell,
            cols: 80,
            rows: 24,
            has_completion_function: self.completion,
        };
        assert_eq!(self.editor.handle(Key::Control(0x1b), &mut cx), Outcome::Continue);
    }

    /// Answers a completion request with `candidates` (`None`: not an array).
    fn answer(&mut self, request: CompletionRequest, candidates: Option<&[&str]>) -> Outcome {
        let candidates = candidates.map(|items| items.iter().map(|item| item.as_bytes().to_vec()).collect());
        let mut cx = Context {
            vars: &mut self.vars,
            history: &mut self.history,
            out: &mut self.out,
            bell: &mut self.bell,
            cols: 80,
            rows: 24,
            has_completion_function: self.completion,
        };
        self.editor.finish_completion(request, candidates, &mut cx)
    }

    /// Types `input`, expecting exactly one completion request.
    fn tab(&mut self, input: &[u8]) -> CompletionRequest {
        let outcomes = self.type_bytes(input);
        match outcomes.as_slice() {
            [Outcome::Complete(request)] => request.clone(),
            other => panic!("expected one completion request, got {other:?}"),
        }
    }

    /// Ends the line as the session does (GNU's `readline_internal_teardown`).
    fn end_line(&mut self) {
        let mut cx = Context {
            vars: &mut self.vars,
            history: &mut self.history,
            out: &mut self.out,
            bell: &mut self.bell,
            cols: 80,
            rows: 24,
            has_completion_function: self.completion,
        };
        self.editor.teardown(&mut cx);
    }

    /// Types `input` and accepts the line with Return, ending it like the session.
    fn accept(&mut self, input: &[u8]) {
        self.type_bytes(input);
        assert_eq!(self.type_bytes(b"\r"), vec![Outcome::Accept]);
        self.end_line();
    }

    /// Starts the next line as the session does: a new editor on an empty line, with
    /// the history position past the last entry.
    fn next_line(&mut self) {
        self.editor = Editor::new(b"> ");
        self.vars.line.clear();
        self.vars.point = 0;
        self.history.start_using();
    }

    /// Returns the line as text.
    fn line(&self) -> String {
        String::from_utf8_lossy(&self.vars.line).into_owned()
    }

    /// Returns whether the bell rang, and clears it.
    fn rang(&mut self) -> bool {
        self.bells() > 0
    }

    /// Returns how many times the bell rang, and clears the count.
    fn bells(&mut self) -> u32 {
        std::mem::take(&mut self.bell)
    }

    /// Returns the history entries as text.
    fn entries(&self) -> Vec<String> {
        (0..self.history.len())
            .filter_map(|index| self.history.get(index))
            .map(|entry| String::from_utf8_lossy(entry).into_owned())
            .collect()
    }
}

/// Typed characters are inserted at the cursor, and Return accepts the line.
#[test]
fn inserts_moves_and_accepts() {
    let mut h = Harness::new();
    assert!(h.type_bytes(b"abc\x01x").is_empty());
    assert_eq!(h.line(), "xabc");
    assert_eq!(h.vars.point, 1);
    h.type_bytes(b"\x05\x02\x02\x7f");
    assert_eq!(h.line(), "xbc");
    assert_eq!(h.type_bytes(b"\r"), vec![Outcome::Accept]);
    assert_eq!(h.vars.done, 1);
}

/// Multi-byte characters move and delete as one unit.
#[test]
fn edits_utf8_characters_whole() {
    let mut h = Harness::new();
    h.type_bytes("aé€".as_bytes());
    h.type_bytes(b"\x02\x7f");
    assert_eq!(h.line(), "a€");
    assert_eq!(h.vars.point, 1);
}

/// Ctrl-D is end of file on an empty line and delete-char otherwise.
#[test]
fn ctrl_d_is_eof_only_on_an_empty_line() {
    let mut h = Harness::new();
    h.type_bytes(b"ab\x01");
    assert!(h.type_bytes(b"\x04").is_empty());
    assert_eq!(h.line(), "b");
    h.type_bytes(b"\x04");
    assert_eq!(h.type_bytes(b"\x04"), vec![Outcome::Eof]);
}

/// Kills go to the kill ring; consecutive kills join, and yank-pop cycles.
#[test]
fn kills_and_yanks() {
    let mut h = Harness::new();
    h.type_bytes(b"one two three");
    h.type_bytes(b"\x17\x17");
    assert_eq!(h.line(), "one ");
    h.type_bytes(b"\x19");
    assert_eq!(h.line(), "one two three");
    h.type_bytes(b"\x01\x0b");
    assert_eq!(h.line(), "");
    h.type_bytes(b"\x19");
    assert_eq!(h.line(), "one two three");
    h.type_bytes(b"\x1by");
    assert_eq!(h.line(), "two three");
}

/// One undo removes a run of typed characters; undoing past the start rings.
#[test]
fn undo_reverts_groups_of_changes() {
    let mut h = Harness::new();
    h.type_bytes(b"abc\x01\x0b");
    assert_eq!(h.line(), "");
    h.type_bytes(b"\x1f");
    assert_eq!(h.line(), "abc");
    h.type_bytes(b"\x1f");
    assert_eq!(h.line(), "");
    h.type_bytes(b"\x1f");
    assert!(h.rang());
}

/// Undo leaves the cursor where GNU's inverse operations do: after the text a deletion
/// put back, at the start of an insertion, after the first change of a group. Each case
/// undoes once and types `Z`; results measured on PHP 8.6.0 with GNU Readline 8.3.
#[test]
fn undo_places_the_cursor_like_gnu() {
    for (keys, line) in [
        (&b"abc\x01\x04"[..], "aZbc"),
        (b"abc\x01\x0b", "abcZ"),
        (b"abc def\x01\x1bd", "abcZ def"),
        (b"abc\x02\x14", "abZc"),
        (b"abc def\x01\x1bu", "abcZ def"),
        (b"abc\x08", "abcZ"),
        (b"abc\x17", "abcZ"),
        (b"abc\x01\x0b\x19", "Z"),
    ] {
        let mut h = Harness::new();
        h.type_bytes(keys);
        h.type_bytes(b"\x1fZ");
        assert_eq!(h.line(), line, "{keys:?}");
        assert!(!h.rang(), "{keys:?}");
    }
}

/// Typed bytes join the insertion before them up to 20 bytes, as GNU's `rl_insert_text`
/// merges one-byte insertions; a multibyte character starts its own step.
#[test]
fn undo_groups_typed_bytes_like_gnu() {
    for (keys, line) in [
        (&b"aaaaaaaaaaaaaaaaaaaaaaaaa"[..], "aaaaaaaaaaaaaaaaaaaaZ"),
        ("aaaaaaaaaaaaaaaaaaaé".as_bytes(), "aaaaaaaaaaaaaaaaaaaZ"),
        ("éé".as_bytes(), "éZ"),
        ("éa".as_bytes(), "Z"),
        (b"ab\x02\x06c", "Z"),
    ] {
        let mut h = Harness::new();
        h.type_bytes(keys);
        h.type_bytes(b"\x1fZ");
        assert_eq!(h.line(), line, "{keys:?}");
    }
}

/// Repeated `yank-last-arg` undoes the word it inserted before inserting the next one,
/// so one undo removes the last word yanked.
#[test]
fn repeated_yank_last_arg_replaces_its_word() {
    let mut h = Harness::with_history(&["a b", "c d"]);
    h.type_bytes(b"\x1b.");
    assert_eq!(h.line(), "d");
    h.type_bytes(b"\x1b.");
    assert_eq!(h.line(), "b");
    h.type_bytes(b"\x1b.");
    assert_eq!((h.line().as_str(), h.rang()), ("", true));
    h.type_bytes(b"\x1b.Z");
    assert_eq!((h.line().as_str(), h.rang()), ("Z", true));

    let mut h = Harness::with_history(&["a b", "c d"]);
    h.type_bytes(b"\x1b.\x1b.\x1fZ");
    assert_eq!(h.line(), "Z");
}

/// `yank-last-arg` takes the last word as GNU History's tokenizer splits the entry:
/// quotes and substitutions stay whole and shell operators are words; an entry without
/// words rings.
#[test]
fn yank_last_arg_takes_the_last_shell_word() {
    for (entry, word, bell) in [
        ("echo \"a b\"", "\"a b\"", false),
        ("ls -l;", ";", false),
        ("cmd 2>&1", "2>&1", false),
        ("x $(foo bar)", "$(foo bar)", false),
        ("   ", "", true),
    ] {
        let mut h = Harness::with_history(&[entry]);
        h.type_bytes(b"\x1b.");
        assert_eq!((h.line().as_str(), h.rang()), (word, bell), "{entry:?}");
    }
}

/// Word commands follow GNU's alphanumeric words.
#[test]
fn word_commands() {
    let mut h = Harness::new();
    h.type_bytes(b"foo bar-baz");
    h.type_bytes(b"\x1bb");
    assert_eq!(h.vars.point, 8);
    h.type_bytes(b"\x1bb\x1bd");
    assert_eq!(h.line(), "foo -baz");
    h.type_bytes(b"\x01\x1bu");
    assert_eq!(h.line(), "FOO -baz");
    h.type_bytes(b"\x1bc");
    assert_eq!(h.line(), "FOO -Baz");
    h.type_bytes(b"\x1b[1;5D");
    assert_eq!(h.vars.point, 5);
}

/// Transpose-chars swaps the characters around the cursor, or the last two at the end.
#[test]
fn transposes_characters() {
    let mut h = Harness::new();
    h.type_bytes(b"abc\x14");
    assert_eq!(h.line(), "acb");
    h.type_bytes(b"\x01\x06\x14");
    assert_eq!(h.line(), "cab");
}

/// Leaving an edited history entry stores the edit there; accepting from history does
/// not change the entry (checked against GNU Readline 8.3).
#[test]
fn history_edits_follow_gnu() {
    let mut h = Harness::with_history(&["one", "two"]);
    h.type_bytes(b"\x1b[AX\x1b[B");
    assert_eq!(h.line(), "");
    assert_eq!(h.entries(), vec!["one", "twoX"]);
    h.type_bytes(b"new\r");
    assert_eq!(h.line(), "new");

    let mut h = Harness::with_history(&["one", "two"]);
    h.type_bytes(b"\x1b[AY");
    assert_eq!(h.type_bytes(b"\r"), vec![Outcome::Accept]);
    assert_eq!(h.line(), "twoY");
    assert_eq!(h.entries(), vec!["one", "two"]);
}

/// The new line survives a trip through history; moving past either end rings.
#[test]
fn history_navigation_keeps_the_new_line() {
    let mut h = Harness::with_history(&["one"]);
    h.type_bytes(b"draft\x10");
    assert_eq!(h.line(), "one");
    h.type_bytes(b"\x10");
    assert!(h.rang());
    h.type_bytes(b"\x0e");
    assert_eq!(h.line(), "draft");
    h.type_bytes(b"\x0e");
    assert!(h.rang());
}

/// With no entry ever added, Up and Alt-< do nothing and keep the line; after the list
/// was emptied they ring instead, and Alt-< on the first entry rings too. Measured on
/// PHP 8.6.0 with GNU Readline 8.3 on a pty.
#[test]
fn history_commands_on_an_empty_list_keep_the_line() {
    for keys in [&b"\x1b<"[..], b"\x1b[A"] {
        let mut h = Harness::new();
        h.type_bytes(b"hello");
        h.type_bytes(keys);
        assert_eq!(h.line(), "hello", "{keys:?}");
        assert!(!h.rang(), "{keys:?}");
        assert_eq!(h.type_bytes(b"\r"), vec![Outcome::Accept]);
        assert_eq!(h.line(), "hello");

        let mut h = Harness::with_history(&["x"]);
        h.history.clear();
        h.type_bytes(b"hello");
        h.type_bytes(keys);
        assert_eq!(h.line(), "hello", "{keys:?}");
        assert!(h.rang(), "{keys:?}");
    }

    let mut h = Harness::with_history(&["first", "second"]);
    h.type_bytes(b"hello\x1b<");
    assert_eq!(h.line(), "first");
    assert!(!h.rang());
    h.type_bytes(b"\x1b<");
    assert_eq!(h.line(), "first");
    assert!(h.rang());
}

/// Accepting a history entry that was edited, left and shown again gives the entry back
/// its original text, while the edited line is the result (GNU's teardown reverts the
/// entry). Measured on PHP 8.6.0 with GNU Readline 8.3 on a pty.
#[test]
fn accepting_a_revisited_entry_restores_it() {
    for (keys, line, entries) in [
        (&b"hello\x1b[AX\x1b[B\x1b[A"[..], "twoX", ["one", "two"]),
        (b"hello\x1b[A\x1b[AX\x1b[B\x1b[A", "oneX", ["one", "two"]),
        (b"hello\x1b[AX\x1b[B\x1b[AY", "twoXY", ["one", "two"]),
        (b"hello\x1b[A\x1b[AX\x1b[B", "two", ["oneX", "two"]),
    ] {
        let mut h = Harness::with_history(&["one", "two"]);
        h.accept(keys);
        assert_eq!(h.line(), line, "{keys:?}");
        assert_eq!(h.entries(), entries, "{keys:?}");
    }
}

/// Alt-> rings on the line being typed and brings it back from a history entry.
#[test]
fn end_of_history_rings_on_the_typed_line() {
    let mut h = Harness::with_history(&["one", "two"]);
    h.type_bytes(b"hello\x1b>");
    assert_eq!(h.line(), "hello");
    assert!(h.rang());
    h.type_bytes(b"\x1b[A\x1b>");
    assert_eq!(h.line(), "hello");
    assert!(!h.rang());
}

/// Entries a completion callback adds or clears while a line is edited move under GNU's
/// history position: the next history command stores the line into the entry it finds
/// there, then moves from it. Each case types `hello `, changes the list as the callback
/// did, sends the keys and accepts; results measured on PHP 8.6.0 with GNU Readline 8.3.
#[test]
fn history_follows_gnu_when_a_callback_changes_the_list() {
    type Change = fn(&mut History);
    let add: Change = |history| history.add(b"extra");
    let clear_add: Change = |history| {
        history.clear();
        history.add(b"new");
    };
    /// The change, the keys, then the line, the history and the bell expected.
    type Case = (Change, &'static [u8], &'static str, &'static [&'static str], bool);
    let cases: [Case; 6] = [
        (add, b"\x1b[A", "two", &["one", "two", "hello "], false),
        (add, b"\x1b<", "one", &["one", "two", "hello "], false),
        (add, b"\x1b[B", "hello ", &["one", "two", "hello "], true),
        (add, b"\x1b[A\x1b[A\x1b[B\x1b[B", "hello ", &["one", "two", ""], false),
        (clear_add, b"\x1b[A", "hello ", &["hello "], true),
        (clear_add, b"\x1b<", "hello ", &["hello "], true),
    ];
    for (change, keys, line, entries, bell) in cases {
        let mut h = Harness::with_history(&["one", "two"]);
        h.type_bytes(b"hello ");
        change(&mut h.history);
        h.type_bytes(keys);
        assert_eq!(h.rang(), bell, "{keys:?}");
        h.accept(b"");
        assert_eq!(h.line(), line, "{keys:?}");
        assert_eq!(h.entries(), entries, "{keys:?}");
    }

    // On an entry when the callback clears the list and adds one.
    for (keys, line, bell) in [(&b"\x1b[A"[..], "two ", true), (b"\x1b[B", "hello", false)] {
        let mut h = Harness::with_history(&["one", "two"]);
        h.type_bytes(b"hello\x1b[A ");
        clear_add(&mut h.history);
        h.type_bytes(keys);
        assert_eq!(h.rang(), bell, "{keys:?}");
        h.accept(b"");
        assert_eq!(h.line(), line, "{keys:?}");
        assert_eq!(h.entries(), ["two "], "{keys:?}");
    }
}

/// The undo list travels with the line through history moves: the typed line gets its
/// list back, an entry keeps the list of the edit stored in it, an undo on an entry
/// updates it, and the end of the line reverts the entry the line was edited on (GNU's
/// `rl_do_undo`, `_rl_unsave_line` and `readline_common_teardown`). Measured on PHP
/// 8.6.0 with GNU Readline 8.3.
#[test]
fn undo_follows_the_line_through_history() {
    /// The history, the keys, then the line and the history expected.
    type Case = (&'static [&'static str], &'static [u8], &'static str, &'static [&'static str]);
    let cases: [Case; 8] = [
        (&["old"], b"ab\x02X\x1b[A\x1b[B\x1f", "ab", &["old"]),
        (&["old"], b"abc\x1b[A\x1b[B\x1f", "", &["old"]),
        (&["one", "two"], b"\x1b[AQ\x02Z\x1b[B\x1b[A\x1f", "twoQ", &["one", "two"]),
        (&["one"], b"\x1b[A\x01X\x1b[B\x1b[A\x1brZ", "Zone", &["one"]),
        (&["one"], b"\x1b[A\x01X\x1b[B\x1b[A\x1br", "one", &["one"]),
        (&["beta"], b"\x1b[AQ\x1b[B\x1b[A\x1f", "beta", &["beta"]),
        // A step that grew is still the entry's list, so leaving does not store again.
        (&["one", "two"], b"hello\x1b[AX\x1b[B\x1b[AY\x1b[B\x1b[A", "twoX", &["one", "two"]),
        (&["one", "two"], b"hello\x1b[AX\x1b[B\x1b[AY\x1b[B\x1b[A\x1f", "two", &["one", "two"]),
    ];
    for (history, keys, line, entries) in cases {
        let mut h = Harness::with_history(history);
        h.accept(keys);
        assert_eq!(h.line(), line, "{keys:?}");
        assert_eq!(h.entries(), entries, "{keys:?}");
        assert!(!h.rang(), "{keys:?}");
    }
}

/// An entry keeps the undo list of the edit stored in it after its line ends, so a later
/// line can undo it, and the end of that line reverts the entry when it is accepted.
#[test]
fn entries_keep_their_undo_list_on_later_lines() {
    for (keys, line) in [(&b"\x1b[A\x1f"[..], "two"), (b"\x1b[A\x1br", "two"), (b"\x1b[A", "twoX")] {
        let mut h = Harness::with_history(&["one", "two"]);
        h.accept(b"\x1b[AX\x1b[A");
        assert_eq!(h.line(), "one");
        assert_eq!(h.entries(), ["one", "twoX"]);
        h.next_line();
        h.accept(keys);
        assert_eq!(h.line(), line, "{keys:?}");
        assert_eq!(h.entries(), ["one", "two"], "{keys:?}");
        assert!(!h.rang(), "{keys:?}");
    }
}

/// An incremental search stores an edit of the entry it starts on, as GNU's
/// `_rl_isearch_init` does, so the end of the line keeps it; past the history entries
/// it searches the line being typed. Measured on PHP 8.6.0 with GNU Readline 8.3.
#[test]
fn search_follows_gnu_from_an_edited_entry() {
    let cases: [(&[u8], &str, &[&str], bool); 5] = [
        (b"\x1b[AQ\x12Q", "betaQ", &["betaQ"], false),
        (b"\x1b[AQ\x13zz", "betaQ", &["betaQ"], true),
        (b"\x1b[AQ\x12\x07", "betaQ", &["betaQ"], false),
        (b"target\x1b[A\x13target", "target", &["beta"], false),
        (b"xx\x1b[A\x13b", "beta", &["beta"], true),
    ];
    for (keys, line, entries, bell) in cases {
        let mut h = Harness::with_history(&["beta"]);
        h.accept(keys);
        assert_eq!(h.line(), line, "{keys:?}");
        assert_eq!(h.entries(), entries, "{keys:?}");
        assert_eq!(h.rang(), bell, "{keys:?}");
    }
}

/// `ESC` ends a search and the key after it runs as a command: `ESC C-g` keeps the
/// line found and rings (GNU's `abort`), while `C-g` alone puts the line back silently.
#[test]
fn escape_ends_a_search_before_its_key() {
    let mut h = Harness::with_history(&["beta"]);
    h.accept(b"\x12b\x1b\x07");
    assert_eq!((h.line().as_str(), h.rang()), ("beta", true));
    let mut h = Harness::with_history(&["beta"]);
    h.accept(b"\x12b\x07");
    assert_eq!((h.line().as_str(), h.rang()), ("", false));
}

/// An Escape nothing follows within GNU's keyboard timeout ends the search by itself:
/// the next key, however late, edits the line found (PHP: `C-r h ESC`, a pause, `X`
/// gives "Xhello world"). Without the pause the Escape would be the Meta prefix of `X`.
#[test]
fn a_lone_escape_ends_a_search() {
    let mut h = Harness::with_history(&["hello world"]);
    h.type_bytes(b"\x12h\x1b");
    assert!(h.editor.waits_after_escape(&h.decoder));
    h.pause();
    assert!(!h.editor.waits_after_escape(&h.decoder));
    h.accept(b"X");
    assert_eq!((h.line().as_str(), h.bells()), ("Xhello world", 0));
    let mut h = Harness::with_history(&["hello world"]);
    h.type_bytes(b"\x12zz\x1b");
    h.pause();
    h.accept(b"X");
    assert_eq!((h.line().as_str(), h.bells()), ("X", 2));
}

/// Escape Escape in a search ends it and runs `M-C-[`, which GNU binds to `complete`:
/// the candidate goes in at the match (PHP: "helloXYZhello world").
#[test]
fn escape_escape_completes_after_a_search() {
    let mut h = Harness::with_history(&["hello world"]);
    let request = h.tab(b"\x12h\x1b\x1b");
    assert_eq!((request.word.as_slice(), request.start, request.end), (&b""[..], 0, 0));
    h.answer(request, Some(&["helloXYZ"]));
    h.accept(b"");
    assert_eq!((h.line().as_str(), h.bells()), ("helloXYZhello world", 0));
}

/// Moving a character past either end of the line rings, as GNU's `rl_forward_char`
/// and `rl_backward_char` do; word motion does not (PHP: 4 bells for `ab`, Right,
/// C-f, C-a, Left, C-b).
#[test]
fn char_motion_rings_at_the_line_edges() {
    let mut h = Harness::new();
    h.type_bytes(b"ab\x1b[C\x06\x01\x1b[D\x02");
    assert_eq!((h.line().as_str(), h.vars.point, h.bells()), ("ab", 0, 4));
    h.type_bytes(b"\x1bb\x1bb\x1bf\x1bf");
    assert_eq!((h.vars.point, h.bells()), (2, 0));
    let mut h = Harness::new();
    h.type_bytes("aé".as_bytes());
    h.type_bytes(b"\x1b[D\x1b[D\x1b[DX");
    assert_eq!((h.line().as_str(), h.bells()), ("Xaé", 1));
}

/// The rest of GNU's default emacs bindings, as PHP 8.6.0 with GNU Readline 8.3 runs
/// them on a pty: `M-C-r` reverts, `M-C-y` yanks the first argument of the previous
/// entry, `C-x Rubout` kills to the start of the line (appending to a kill just
/// before it), `C-Delete` kills a word, tilde expansion, and the bell for unbound
/// `M-C-`, `C-x` and control keys; the keyboard macro keys do nothing.
#[test]
fn default_bindings_follow_gnu() {
    /// The history, the keys, then the line and the bells expected.
    type Case = (&'static [&'static str], &'static [u8], &'static str, u32);
    let cases: [Case; 16] = [
        (&[], b"ab\x1b\x01", "ab", 1),
        (&[], b"ab\x1b\x12", "", 0),
        (&["one two three"], b"\x1b\x19", "two", 0),
        (&["one"], b"\x1b\x19", "", 1),
        (&["one 'two three' four"], b"\x1b\x19", "'two three'", 0),
        (&["one two"], b"x\x1b\x19\x1f", "x", 0),
        (&[], b"ab\x18\x7f", "", 0),
        (&[], b"ab\x01\x18\x7f", "ab", 1),
        (&[], b"abc def\x17\x18\x7f\x19", "abc def", 0),
        (&[], b"ab\x18a", "ab", 1),
        (&[], b"ab\x18\x01", "ab", 1),
        (&[], b"ab\x18(x\x18)", "abx", 0),
        (&[], b"ab cd\x01\x1b[3;5~", " cd", 0),
        (&[], b"ab cd\x01\x1b[3;5~\x1b[3;5~\x19", "ab cd", 0),
        (&[], b"ab\x1e", "ab", 1),
        (&[], b"ab\x1b\x0ac", "abc", 0),
    ];
    for (history, keys, line, bells) in cases {
        let mut h = Harness::with_history(history);
        h.accept(keys);
        assert_eq!((h.line().as_str(), h.bells()), (line, bells), "{keys:?}");
    }
}

/// Kill commands follow GNU's: one that kills nothing is not a kill, so the next kill
/// starts a new entry; every kill leaves the mark at the cursor (emacs mode), so
/// `C-x C-x` stays; `C-u` and `C-w` ring at the start of the line; `C-w` stops only at
/// a space or a tab, so it kills through a newline. Measured on PHP 8.6.0
/// with GNU Readline 8.3 on a pty.
#[test]
fn kill_commands_follow_gnu() {
    /// The keys, then the line and the bells expected.
    type Case = (&'static [u8], &'static str, u32);
    let cases: [Case; 18] = [
        (b"xx ab\x16\ncd\x17", "xx ", 0),
        (b"xx ab\x16\ncd\x17\x19\x19", "xx ab\ncdab\ncd", 0),
        (b"hello\x17x\x1b[3;5~\x15\x19", "x", 0),
        (b"hello\x17x\x1bd\x15\x19", "x", 0),
        (b"hello world\x01\x00\x1bf\x06\x1b[3;5~\x18\x18X", "hello X", 0),
        (b"hello world\x01\x00\x1bf\x06\x1bd\x18\x18X", "hello X", 0),
        (b"abc\x01\x00\x06\x0b\x18\x18X", "aX", 0),
        (b"abc\x00\x0b\x01\x18\x18X", "abcX", 0),
        (b"ab\x01\x15", "ab", 1),
        (b"ab\x01\x17", "ab", 1),
        (b"ab\x17x\x0b\x15\x19", "x", 0),
        (b"ab\x17x\x01\x1b\x7f\x0b\x19", "x", 0),
        (b"ab cd\x00\x17\x18\x18X", "ab X", 0),
        (b"ab cd\x01\x00\x05\x1b\x7f\x18\x18X", "ab X", 0),
        (b"ab cd\x01\x00\x05\x1b\x08\x18\x18X", "ab X", 0),
        (b"ab cd\x00\x01\x1bf\x15\x18\x18X", "X cd", 0),
        (b"ab cd\x01\x00\x05\x18\x7f\x18\x18X", "X", 0),
        (b"ab\x01\x00\x05\x1b\x7f\x1b\x7f\x19", "ab", 0),
    ];
    for (keys, line, bells) in cases {
        let mut h = Harness::new();
        h.accept(keys);
        assert_eq!((h.line().as_str(), h.bells()), (line, bells), "{keys:?}");
    }
}

/// Page Up and Page Down run GNU's `history-search-backward` / `-forward`: entries
/// that start with the text before the cursor, the cursor after it and the mark at the
/// end, repeats keeping the prefix and skipping an entry equal to the last one found, a
/// bell when nothing matches, and Up / Down for an empty prefix. Measured on PHP 8.6.0
/// with GNU Readline 8.3 on a pty.
#[test]
fn page_keys_search_the_history_by_prefix() {
    /// The history, the keys, then the line and the bells expected.
    type Case = (&'static [&'static str], &'static [u8], &'static str, u32);
    const WORDS: &[&str] = &["hello", "help", "world"];
    let cases: [Case; 20] = [
        (WORDS, b"he\x1b[5~", "help", 0),
        (WORDS, b"he\x1b[5~\x1b[5~", "hello", 0),
        (WORDS, b"he\x1b[5~\x1b[5~\x1b[6~", "help", 0),
        (WORDS, b"he\x1b[5~\x1b[5~\x1b[5~", "hello", 1),
        (WORDS, b"zz\x1b[5~", "zz", 1),
        (WORDS, b"\x1b[6~", "", 1),
        (WORDS, b"\x1b[5~", "world", 0),
        (WORDS, b"\x1b[5~\x1b[5~", "help", 0),
        (WORDS, b"he\x1b[5~X", "heXlp", 0),
        (WORDS, b"he\x1b[5~\x18\x18X", "helpX", 0),
        (WORDS, b"he\x1b[5~Z\x1b[5~", "heZlp", 1),
        (WORDS, b"he\x1b[5~\x1b[6~", "help", 1),
        (WORDS, b"he\x1b[5~\x1b[6~\x1b[6~", "help", 2),
        (WORDS, b"hex\x02\x1b[5~", "help", 0),
        (&["foo", "foo", "bar", "foo"], b"f\x1b[5~\x1b[5~", "foo", 0),
        (&["foo", "foo", "bar", "foo"], b"f\x1b[5~\x1b[5~\x1b[6~", "foo", 0),
        (&["foo", "fob", "foo"], b"fo\x1b[5~\x1b[5~\x1b[5~", "foo", 0),
        (WORDS, b"\x1b[A\x1b[A\x01\x06\x06\x1b[6~", "help", 1),
        (WORDS, b"he\x1b[5~\x1f", "help", 1),
        (WORDS, b"\x12wor\x1b[5~", "help", 0),
    ];
    for (history, keys, line, bells) in cases {
        let mut h = Harness::with_history(history);
        h.accept(keys);
        assert_eq!((h.line().as_str(), h.bells()), (line, bells), "{keys:?}");
    }
}

/// A quoted NUL (`C-v C-@`) follows GNU's C strings: `_rl_insert_char` inserts nothing,
/// also in overwrite mode, so undo then takes back the text typed before it; in an
/// incremental search it joins the query, which then matches where a line ends
/// (`STREQN`). Measured on PHP 8.6.0 with GNU Readline 8.3 on a pty.
#[test]
fn a_quoted_nul_follows_gnu() {
    /// The history, the keys, then the line and the bells expected.
    type Case = (&'static [&'static str], &'static [u8], &'static str, u32);
    const WORDS: &[&str] = &["hello", "help", "world"];
    let cases: [Case; 18] = [
        (&[], b"a\x16\x00b", "ab", 0),
        (&[], b"abc\x16\x00\x1f", "", 0),
        (&[], b"abc\x16\x00\x16\x00\x1f", "", 0),
        (&[], b"abc\x01\x1b[2~\x16\x00", "abc", 0),
        (&[], b"abc\x01\x1b[2~\x16\x00\x1f", "", 0),
        (WORDS, b"he\x16\x00x\x1b[5~Z", "hexZ", 1),
        (WORDS, b"he\x16\x00x\x1b[5~\x1b[5~\x1b[6~Z", "hexZ", 3),
        (WORDS, b"\x16\x00x\x1b[5~Z", "xZ", 1),
        (WORDS, b"\x16\x00x\x1b[5~\x01Z", "Zx", 1),
        (WORDS, b"\x12\x16\x00\n", "", 0),
        (WORDS, b"\x12\x16\x00l\n", "", 0),
        (WORDS, b"\x12l\x16\x00\n", "world", 1),
        (WORDS, b"\x12\x16\x00\x12\n", "", 1),
        (WORDS, b"\x13\x16\x00\n", "", 1),
        (WORDS, b"he\x12\x16\x00\n", "he", 0),
        (WORDS, b"he\x01\x12\x16\x00\n", "he", 1),
        (WORDS, b"\x12\x16\x00\x7fo\n", "world", 2),
        (WORDS, b"a\x16\x00b", "ab", 0),
    ];
    for (history, keys, line, bells) in cases {
        let mut h = Harness::with_history(history);
        h.accept(keys);
        let rang = h.bells();
        assert_eq!((h.vars.line.as_slice(), rang), (line.as_bytes(), bells), "{keys:?}");
    }
}

/// The incremental-search prompt shows the query up to its first NUL, as GNU's
/// `rl_display_search` copies it as a C string, while the search keeps the whole query.
#[test]
fn the_search_prompt_stops_at_a_quoted_nul() {
    let mut h = Harness::with_history(&["hello", "help", "world"]);
    h.type_bytes(b"\x12\x16\x00l");
    let search = h.editor.search.as_ref().expect("searching");
    assert_eq!(search.query, b"\0l");
    assert_eq!(search_prompt(search), b"(reverse-i-search)`': ");
    assert_eq!(h.bells(), 0);
}

/// A NUL byte that `readline_info('line_buffer', ...)` put in the line follows GNU's C
/// strings: a history search takes the text before it as the prefix and keeps the
/// cursor where the series started (so a prefix that is only the NUL finds nothing),
/// the kill ring and yanks stop at it, and an incremental search scans the line up to
/// the NUL but compares at the cursor first, so it can match a byte after the NUL
/// before the line is cut there. Measured on PHP 8.6.0 with GNU Readline 8.3
/// on a pty, setting the line from a callback handler after the cursor reached the
/// given column; PHP returns the line up to its first NUL.
#[test]
fn a_nul_in_the_line_follows_gnu() {
    /// The line set, the cursor it is set at, the keys, then the line returned (up to
    /// its first NUL) and the bells expected.
    type Case = (&'static [u8], usize, &'static [u8], &'static str, u32);
    let cases: [Case; 31] = [
        (b"he\0x", 3, b"\x12x", "he", 0),
        (b"he\0xy", 5, b"\x12y", "he", 1),
        (b"he\0x", 3, b"\x12xQ", "he", 1),
        (b"he\0x", 3, b"\x12x\nQ", "heQ", 0),
        (b"he\0x", 3, b"\x12x\x12", "he", 1),
        (b"he\0x", 3, b"\x12x\x12\nQ", "Qhe", 1),
        (b"he\0x", 2, b"\x13x", "he", 1),
        (b"he\0x", 2, b"\x13x\nQ", "heQ", 1),
        (b"he\0x", 3, b"\x13x\nQ", "Qhe", 1),
        (b"he\0x", 4, b"\x12\x12\nQ", "heQ", 0),
        (b"he\0x", 3, b"\x12x\x13\nQ", "Qhe", 1),
        (b"he\0x", 3, b"\x12h\nQ", "Qhe", 0),
        (b"he\0x", 4, b"\x12e\nQ", "hQelp", 0),
        (b"he\0xy", 5, b"\x12y\nQ", "Qhe", 1),
        (b"he\0xy", 3, b"\x12xy\nQ", "heQ", 0),
        (b"he\0xy", 3, b"\x12x\x07Q", "heQ", 0),
        (b"he\0x", 4, b"\x1b[5~Z", "helpZ", 0),
        (b"he\0x", 4, b"\x1b[5~\x1b[5~Z", "hellZo", 0),
        (b"he\0x", 4, b"\x1b[5~\x1b[5~\x1b[6~Z", "helpZ", 0),
        (b"he\0x", 4, b"\x1b[5~\x1b[5~\x1b[5~Z", "hellZo", 1),
        (b"he\0x", 4, b"\x1b[5~\x18\x18Z", "helpZ", 0),
        (b"he\0x", 4, b"\x1b[6~Z", "he", 1),
        (b"\0x", 2, b"\x1b[5~Z", "", 1),
        (b"\0x", 2, b"\x1b[5~\x01Z", "Z", 1),
        (b"\0x", 2, b"\x1b[6~Z", "", 1),
        (b"he\0xyy", 6, b"\x1b[5~", "help", 0),
        (b"ab\0cd", 4, b"\x01\x0b\x19\x19", "abab", 0),
        (b"ab\0cd", 4, b"\x0b\x15\x19", "abd", 0),
        (b"ab\0cd", 4, b"\x15\x05\x0b\x19\x19", "dabab", 0),
        (b"ab\0cd", 4, b"\x01\x0b\x19\x1by", "ab", 0),
        (b"ab\0cd", 4, b"\x01\x0bx\x0b\x19\x1by\x19", "xabab", 0),
    ];
    for (line, column, keys, expected, bells) in cases {
        let mut h = Harness::with_history(&["hello", "help", "world"]);
        h.type_bytes(&b"abcdef"[..column]);
        h.vars.line = line.to_vec();
        h.accept(keys);
        let rang = h.bells();
        let returned = crate::history::c_string(&h.vars.line);
        assert_eq!((returned, rang), (expected.as_bytes(), bells), "{line:?} {keys:?}");
    }
}

/// `M-&` and `M-~` expand a word starting with `~` around the cursor, as GNU's
/// `rl_tilde_expand`: an unknown user and a `~` inside a word stay, and undo gives the
/// word back.
#[test]
fn tilde_expand_follows_gnu() {
    let home = String::from_utf8(crate::complete::tilde_expand(b"~")).unwrap();
    /// The keys, then the line expected.
    type Case = (&'static [u8], String);
    let cases: [Case; 7] = [
        (b"~\x1b&", home.clone()),
        (b"~\x1b&\x1f", "~".to_string()),
        (b"ls ~/x\x1b&", format!("ls {home}/x")),
        (b"ls ~/x\x01\x1bf\x1b&", "ls ~/x".to_string()),
        (b"~nosuchuserx\x1b&X", "~nosuchuserxX".to_string()),
        (b"a~b\x1b~X", "a~bX".to_string()),
        (b"~ x\x01\x06\x1b&X", format!("{home}X x")),
    ];
    for (keys, line) in cases {
        let mut h = Harness::new();
        h.accept(keys);
        assert_eq!((h.line(), h.bells()), (line, 0), "{keys:?}");
    }
}

/// `M-C-l` clears the screen and its scrollback before redrawing, as GNU's
/// `clear-display` writes them for xterm.
#[test]
fn meta_ctrl_l_clears_the_scrollback() {
    let mut h = Harness::new();
    h.type_bytes(b"ab\x1b\x0c");
    assert!(h.out.windows(11).any(|window| window == b"\x1b[H\x1b[2J\x1b[3J"));
    assert_eq!(h.line(), "ab");
}

/// The incremental search follows GNU's `_rl_isearch_dispatch` key by key: `C-j` stops
/// on the match, rubout shortens the query where the search stands, a failed pass keeps
/// its scan position for the cursor, repeating skips lines equal to the last match,
/// `C-w` / `C-y` grow the query from the line, and switching direction on an empty
/// query fails. Lines, history and bell counts measured on PHP 8.6.0 with GNU Readline
/// 8.3 on a pty.
#[test]
fn search_keys_follow_gnu() {
    /// The history, the keys, then the line and the bells expected.
    type Case = (&'static [&'static str], &'static [u8], &'static str, u32);
    let cases: [Case; 11] = [
        (&["hello"], b"\x12e\nX", "hXello", 0),
        (&["ab"], b"\x12a\x7f", "ab", 2),
        (&["ab", "a"], b"\x12ab\x7f", "ab", 0),
        (&["hello"], b"\x12ez\x06X", "hXello", 1),
        (&["zz", "foo", "foo"], b"\x12f\x12\x10", "foo", 1),
        (&["hello"], b"\x12\x13", "", 1),
        (&["hello"], b"\x12\x12", "", 0),
        (&["hello world"], b"\x12o\x17", "hello world", 0),
        (&["hello world"], b"\x12w\x19", "hello world", 0),
        (&["foo bar", "baz"], b"\x12ba\x08\x08\x08", "baz", 5),
        (&["foo bar"], b"\x1b[A\x01\x13o\x13\x13\x13", "foo bar", 3),
    ];
    for (history, keys, line, bells) in cases {
        let mut h = Harness::with_history(history);
        h.accept(keys);
        assert_eq!((h.line().as_str(), h.bells()), (line, bells), "{keys:?}");
    }
}

/// An empty search reuses the string of the last search, even one from an earlier line
/// (GNU's `last_isearch_string`).
#[test]
fn an_empty_search_reuses_the_last_string() {
    let mut h = Harness::with_history(&["hello", "help"]);
    h.accept(b"\x12he");
    assert_eq!(h.line(), "help");
    let carried = h.editor.take_carried();
    h.next_line();
    h.editor.set_carried(carried);
    h.accept(b"\x12\x12");
    assert_eq!((h.line().as_str(), h.bells()), ("help", 0));
}

/// Ctrl-R searches backwards as the query grows and Return accepts the match.
#[test]
fn reverse_incremental_search() {
    let mut h = Harness::with_history(&["one", "two", "ten"]);
    h.type_bytes(b"\x12o");
    h.type_bytes(b"n");
    assert_eq!(h.type_bytes(b"\r"), vec![Outcome::Accept]);
    assert_eq!(h.line(), "one");
}

/// Ctrl-G abandons a search and restores the line.
#[test]
fn abandoned_search_restores_the_line() {
    let mut h = Harness::with_history(&["alpha"]);
    h.type_bytes(b"draft\x12al\x07");
    assert_eq!(h.line(), "draft");
    assert!(!h.rang());
    assert!(h.type_bytes(b"x").is_empty());
    assert_eq!(h.line(), "draftx");
}

/// Tab asks PHP for candidates with the word and its range, like GNU passes them.
#[test]
fn tab_requests_completion_of_the_current_word() {
    let mut h = Harness::new();
    let request = h.tab(b"x he\t");
    assert_eq!(request.word, b"he");
    assert_eq!((request.start, request.end), (2, 4));
    assert_eq!(h.answer(request, Some(&["hello", "x"])), Outcome::Continue);
    assert_eq!(h.line(), "x hello ");
}

/// An ambiguous word is completed to the common prefix with a bell; a second Tab that
/// changed nothing lists the matches.
#[test]
fn ambiguous_completion_rings_then_lists() {
    let mut h = Harness::new();
    let request = h.tab(b"fo\t");
    h.answer(request, Some(&["foo", "foobar", "fox"]));
    assert_eq!(h.line(), "fo");
    assert!(h.rang());
    let request = h.tab(b"\t");
    assert_eq!(request.what, What::List);
    h.out.clear();
    h.answer(request, Some(&["foo", "foobar", "fox"]));
    let shown = String::from_utf8_lossy(&h.out).into_owned();
    assert!(shown.contains("foo     foobar  fox"), "listing was {shown:?}");
}

/// A completion that extends the word makes the next Tab insert again rather than
/// list, as GNU's `completion_changed_buffer` does.
#[test]
fn completion_that_changed_the_line_does_not_list() {
    let mut h = Harness::new();
    let request = h.tab(b"a\t");
    h.answer(request, Some(&["alpha", "alps"]));
    assert_eq!(h.line(), "alp");
    assert!(h.rang());
    let request = h.tab(b"\t");
    assert_eq!(request.what, What::Insert);
    h.answer(request, Some(&["alpha", "alps"]));
    assert!(h.rang());
    assert_eq!(h.tab(b"\t").what, What::List);
}

/// An empty array inserts nothing but still appends the completion character.
#[test]
fn empty_candidate_array_appends_the_character() {
    let mut h = Harness::new();
    let request = h.tab(b"ab\t");
    h.answer(request, Some(&[]));
    assert_eq!(h.line(), "ab ");
}

/// The append character and its suppression are honoured, and reset for each attempt.
#[test]
fn append_character_settings() {
    let mut h = Harness::new();
    let request = h.tab(b"he\t");
    h.vars.completion_append_character = b'/';
    h.answer(request, Some(&["hello"]));
    assert_eq!(h.line(), "hello/");
    let request = h.tab(b" wo\t");
    assert_eq!(h.vars.completion_append_character, b' ');
    h.vars.completion_suppress_append = true;
    h.answer(request, Some(&["world"]));
    assert_eq!(h.line(), "hello/ world");
}

/// With `attempted_completion_over` set, no match is a bell instead of filename
/// completion, and the flag is cleared.
#[test]
fn attempted_completion_over_skips_filenames() {
    let mut h = Harness::new();
    let request = h.tab(b"zz-nothing\t");
    h.vars.attempted_completion_over = 1;
    h.answer(request, Some(&["other"]));
    assert_eq!(h.line(), "zz-nothing");
    assert!(h.rang());
    assert_eq!(h.vars.attempted_completion_over, 0);
}

/// Setting `done` from the completion callback accepts the line.
#[test]
fn done_set_by_the_callback_accepts() {
    let mut h = Harness::new();
    let request = h.tab(b"he\t");
    h.vars.done = 1;
    assert_eq!(h.answer(request, Some(&["hello"])), Outcome::Accept);
    assert_eq!(h.line(), "hello ");
}

/// A bracketed paste is inserted as one unit with `\r` turned into `\n`.
#[test]
fn paste_inserts_text_literally() {
    let mut h = Harness::new();
    h.type_bytes(b"x");
    let mut cx = Context {
        vars: &mut h.vars,
        history: &mut h.history,
        out: &mut h.out,
        bell: &mut h.bell,
        cols: 80,
        rows: 24,
        has_completion_function: true,
    };
    h.editor.paste(b"a\rb\tc", &mut cx);
    assert_eq!(h.line(), "xa\nb\tc");
    assert_eq!(h.vars.mark, 1);
    h.type_bytes(b"\x1f");
    assert_eq!(h.line(), "x");
}

/// Ctrl-V inserts the next control character literally.
#[test]
fn quoted_insert_takes_the_next_key() {
    let mut h = Harness::new();
    h.type_bytes(b"\x16\x09\x16\x01");
    assert_eq!(h.vars.line, b"\t\x01");
}
