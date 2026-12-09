//! Purpose:
//! One `parse_ini_*` call: the parse itself, the constants it names, and its callbacks.
//!
//! Called from:
//! - `crate::abi` (the C ABI the compiled prelude and Magician call) and the unit tests.
//!
//! Key details:
//! - Constants live in the compiled program, so the parse runs twice when a value names one:
//!   the first pass records the names (nothing in the grammar depends on their values), the
//!   caller answers each through `resolve`, and `finish` parses again with the answers.
//! - A string is scanned up to its first NUL like `zend_ini_prepare_string_for_scanning()`;
//!   a file is scanned whole under the name it was opened with.
//! - An invalid scanner mode is a warning with no position, a syntax error carries php's
//!   "in FILE on line N" text, and both leave no events.

use crate::parser::Parse;
use crate::scanner::{Scanner, MODE_NORMAL, MODE_RAW, MODE_TYPED};
use crate::value::Event;

/// Why a parse produced no array.
#[derive(Debug, Clone, PartialEq)]
pub enum Failure {
    /// `Invalid scanner mode`, raised before scanning.
    InvalidMode,
    /// A syntax error, worded as `ini_error()` does, newline included.
    Syntax(String),
}

/// One parse and its outcome.
pub struct Session {
    input: Vec<u8>,
    mode: i64,
    filename: String,
    constants: Vec<(Vec<u8>, Option<Vec<u8>>)>,
    events: Vec<Event>,
    failure: Option<Failure>,
}

impl Session {
    /// Starts a parse. `filename` is `None` for `parse_ini_string`, which php names "Unknown".
    pub fn open(input: &[u8], mode: i64, filename: Option<&[u8]>) -> Session {
        let scanned: &[u8] = match filename {
            None => &input[..input.iter().position(|b| *b == 0).unwrap_or(input.len())],
            Some(_) => input,
        };
        let mut session = Session {
            input: scanned.to_vec(),
            mode,
            filename: filename.map_or_else(|| "Unknown".to_string(), |n| String::from_utf8_lossy(n).into_owned()),
            constants: Vec::new(),
            events: Vec::new(),
            failure: None,
        };
        if !matches!(mode, MODE_NORMAL | MODE_RAW | MODE_TYPED) {
            session.failure = Some(Failure::InvalidMode);
            return session;
        }
        session.parse(true);
        session
    }

    /// Runs the parser; the first pass records constant names, the second reads the answers.
    fn parse(&mut self, discover: bool) {
        let table = std::mem::take(&mut self.constants);
        let mut names: Vec<Vec<u8>> = Vec::new();
        let mut lookup = |name: &[u8]| -> Option<Vec<u8>> {
            if discover {
                if !names.iter().any(|known| known == name) {
                    names.push(name.to_vec());
                }
                None
            } else {
                table.iter().find(|(known, _)| known == name).and_then(|(_, value)| value.clone())
            }
        };
        let mut parse = Parse {
            scanner: Scanner::new(&self.input, self.mode),
            mode: self.mode,
            events: Vec::new(),
            constant: &mut lookup,
        };
        let outcome = parse.run(&self.filename);
        let events = std::mem::take(&mut parse.events);
        drop(parse);
        match outcome {
            Ok(()) => {
                self.events = events;
                self.failure = None;
            }
            Err(error) => {
                self.events.clear();
                self.failure = Some(Failure::Syntax(error.message));
            }
        }
        self.constants = if discover { names.into_iter().map(|n| (n, None)).collect() } else { table };
    }

    /// The failure, when the parse produced no array.
    pub fn failure(&self) -> Option<&Failure> {
        self.failure.as_ref()
    }

    /// The constant names the values mention, in first-use order.
    pub fn constant_names(&self) -> Vec<&[u8]> {
        self.constants.iter().map(|(name, _)| name.as_slice()).collect()
    }

    /// Answers one constant: its string value, or `None` when it is not defined.
    pub fn resolve(&mut self, index: usize, value: Option<Vec<u8>>) {
        if let Some(slot) = self.constants.get_mut(index) {
            slot.1 = value;
        }
    }

    /// Parses again with the constants' answers, when there are constants to substitute.
    ///
    /// `true`, `false` and `null` are php's special constants (`zend_get_special_const`), matched
    /// in any case before the caller's answer is consulted: `${v:-true}` yields "1".
    pub fn finish(&mut self) {
        for (name, value) in &mut self.constants {
            if name.eq_ignore_ascii_case(b"true") {
                *value = Some(b"1".to_vec());
            } else if name.eq_ignore_ascii_case(b"false") || name.eq_ignore_ascii_case(b"null") {
                *value = Some(Vec::new());
            }
        }
        if self.failure.is_none() && !self.constants.is_empty() {
            self.parse(false);
        }
    }

    /// The callbacks php's parser would have made, in order.
    pub fn events(&self) -> &[Event] {
        &self.events
    }
}
