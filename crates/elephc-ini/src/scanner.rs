//! Purpose:
//! The INI scanner of php-src (`Zend/zend_ini_scanner.l`), driving a re2c-generated lexer core.
//!
//! Called from:
//! - `crate::parser`, which asks for one token at a time like the bison driver does.
//!
//! Key details:
//! - `scan.re` carries the rules, one numbered action each; `scan_gen.rs` is its re2c output
//!   (`re2c --lang rust -c --case-inverted --no-generation-date -o scan_gen.rs scan.re`). The numbered actions
//!   are carried out here, in `Scanner::lex`, exactly as the `.l` file's C actions are.
//! - The input is copied into a buffer that ends in NUL padding, because the generated core
//!   and several actions read one byte past the limit just as the C scanner does.
//! - Typed mode types a token's value only while the scanner is in `ST_VALUE` or `ST_RAW`.

use crate::value::Value;

include!("scan_gen.rs");

/// Token numbers of the bison grammar (`%token` order, starting at 258).
pub(crate) mod tok {
    pub(crate) const END: i32 = 0;
    pub(crate) const TC_SECTION: i32 = 258;
    pub(crate) const TC_RAW: i32 = 259;
    pub(crate) const TC_CONSTANT: i32 = 260;
    pub(crate) const TC_NUMBER: i32 = 261;
    pub(crate) const TC_STRING: i32 = 262;
    pub(crate) const TC_WHITESPACE: i32 = 263;
    pub(crate) const TC_LABEL: i32 = 264;
    pub(crate) const TC_OFFSET: i32 = 265;
    pub(crate) const TC_DOLLAR_CURLY: i32 = 266;
    pub(crate) const TC_VARNAME: i32 = 267;
    pub(crate) const TC_QUOTED_STRING: i32 = 268;
    pub(crate) const TC_FALLBACK: i32 = 269;
    pub(crate) const BOOL_TRUE: i32 = 270;
    pub(crate) const BOOL_FALSE: i32 = 271;
    pub(crate) const NULL_NULL: i32 = 272;
    pub(crate) const END_OF_LINE: i32 = 273;
}

/// `INI_SCANNER_NORMAL`, `INI_SCANNER_RAW` and `INI_SCANNER_TYPED`.
pub const MODE_NORMAL: i64 = 0;
pub const MODE_RAW: i64 = 1;
pub const MODE_TYPED: i64 = 2;

/// A semantic value on the parser stack: the zval plus its `Z_EXTRA` number mark.
#[derive(Debug, Clone)]
pub(crate) struct Sv {
    pub(crate) value: Value,
    /// `INI_ZVAL_IS_NUMBER`: the string came from a `TC_NUMBER` token.
    pub(crate) is_number: bool,
}

impl Sv {
    pub(crate) fn empty() -> Sv {
        Sv { value: Value::Str(Vec::new()), is_number: false }
    }
}

/// The matcher's cursor over the padded input.
pub(crate) struct Cursor {
    buf: Vec<u8>,
    cursor: usize,
    marker: usize,
    limit: usize,
    state: usize,
}

impl Cursor {
    #[inline]
    unsafe fn peek(&self) -> u8 {
        self.buf.get(self.cursor).copied().unwrap_or(0)
    }
}

/// Scanner state: `SCNG` of the C scanner.
pub(crate) struct Scanner {
    cur: Cursor,
    start: usize,
    text: usize,
    leng: usize,
    stack: Vec<usize>,
    mode: i64,
    lineno: i32,
}

impl Scanner {
    /// Scans `input`, which the caller has already truncated where php would stop.
    pub(crate) fn new(input: &[u8], mode: i64) -> Scanner {
        let mut buf = input.to_vec();
        buf.extend_from_slice(&[0; 64]);
        Scanner {
            cur: Cursor { buf, cursor: 0, marker: 0, limit: input.len(), state: YYC_INITIAL },
            start: 0,
            text: 0,
            leng: 0,
            stack: Vec::new(),
            mode,
            lineno: 1,
        }
    }

    /// The scanner's current line, as `zend_ini_scanner_get_lineno()`.
    pub(crate) fn lineno(&self) -> i32 {
        self.lineno
    }

    fn at(&self, i: usize) -> u8 {
        self.cur.buf.get(i).copied().unwrap_or(0)
    }

    fn push_state(&mut self, state: usize) {
        self.stack.push(self.cur.state);
        self.cur.state = state;
    }

    fn pop_state(&mut self) {
        if let Some(state) = self.stack.pop() {
            self.cur.state = state;
        }
    }

    fn text_bytes(&self) -> &[u8] {
        &self.cur.buf[self.text..self.text + self.leng]
    }

    fn eat_leading_whitespace(&mut self) {
        while self.leng > 0 && matches!(self.at(self.text), b' ' | b'\t') {
            self.text += 1;
            self.leng -= 1;
        }
    }

    /// `EAT_TRAILING_WHITESPACE_EX(ch)`; pass `None` for plain `EAT_TRAILING_WHITESPACE()`.
    fn eat_trailing_whitespace(&mut self, extra: Option<u8>) {
        while self.leng > 0 {
            let c = self.at(self.text + self.leng - 1);
            if Some(c) == extra || matches!(c, b'\n' | b'\r' | b'\t' | b' ') {
                self.leng -= 1;
            } else {
                break;
            }
        }
    }

    /// `RETURN_TOKEN(type, str, len)`: typed values only inside a value or raw state.
    fn token(&self, id: i32, text: &[u8]) -> (i32, Sv) {
        let typed = self.mode == MODE_TYPED
            && (self.cur.state == YYC_ST_VALUE || self.cur.state == YYC_ST_RAW);
        let value = match id {
            tok::BOOL_TRUE | tok::BOOL_FALSE if typed => Value::Bool(id == tok::BOOL_TRUE),
            tok::NULL_NULL if typed => Value::Null,
            _ => Value::Str(text.to_vec()),
        };
        (id, Sv { value, is_number: false })
    }

    /// `RETURN_TOKEN` over the current match.
    fn token_text(&self, id: i32) -> (i32, Sv) {
        let text = self.text_bytes().to_vec();
        self.token(id, &text)
    }

    fn bare(&self, id: i32) -> (i32, Sv) {
        (id, Sv::empty())
    }

    /// `zend_ini_escape_string()`: folds the escapes of a double-quoted run, counting lines.
    fn escape_string(&mut self, text: &[u8], quote: u8) -> Vec<u8> {
        let end = text.len();
        let at = |i: usize| text.get(i).copied().unwrap_or(0);
        let mut out = Vec::with_capacity(end);
        let mut s = 0;
        while s < end {
            if at(s) == b'\\' {
                s += 1;
                if s >= end {
                    out.push(b'\\');
                    continue;
                }
                match at(s) {
                    b'"' if at(s) != quote => {
                        out.push(b'\\');
                        out.push(at(s));
                    }
                    b'"' | b'\\' | b'$' => out.push(at(s)),
                    other => {
                        out.push(b'\\');
                        out.push(other);
                    }
                }
            } else {
                out.push(at(s));
            }
            if at(s) == b'\n' || (at(s) == b'\r' && at(s + 1) != b'\n') {
                self.lineno += 1;
            }
            s += 1;
        }
        out
    }

    /// The next token and its value, `ini_lex()`.
    pub(crate) fn lex(&mut self) -> (i32, Sv) {
        loop {
            self.text = self.cur.cursor;
            if self.cur.cursor >= self.cur.limit {
                if self.cur.state == YYC_ST_VALUE || self.cur.state == YYC_ST_RAW {
                    self.cur.state = YYC_INITIAL;
                    return self.bare(tok::END_OF_LINE);
                }
                return self.bare(tok::END);
            }
            // Eat any UTF-8 BOM in the first three bytes.
            if self.cur.cursor == self.start
                && self.cur.cursor + 3 < self.cur.limit
                && self.cur.buf[self.cur.cursor..self.cur.cursor + 3] == [0xef, 0xbb, 0xbf]
            {
                self.cur.cursor += 3;
                continue;
            }
            let rule = re2c_scan(&mut self.cur);
            self.leng = self.cur.cursor - self.text;
            match rule {
                1 => {
                    self.cur.state =
                        if self.mode == MODE_RAW { YYC_ST_SECTION_RAW } else { YYC_ST_SECTION_VALUE };
                    return self.bare(tok::TC_SECTION);
                }
                2 => {
                    if self.at(self.text) == b'\'' && self.at(self.text + self.leng - 1) == b'\'' {
                        self.text += 1;
                        self.leng -= 2;
                    }
                    return self.token_text(tok::TC_RAW);
                }
                3 => {
                    self.cur.state = YYC_INITIAL;
                    self.lineno += 1;
                    return self.bare(i32::from(b']'));
                }
                4 => {
                    self.eat_leading_whitespace();
                    self.eat_trailing_whitespace(Some(b'['));
                    self.cur.state = YYC_ST_OFFSET;
                    return self.token_text(tok::TC_OFFSET);
                }
                5 => {
                    self.cur.state = YYC_INITIAL;
                    return self.bare(i32::from(b']'));
                }
                6 => {
                    self.push_state(YYC_ST_VARNAME);
                    return self.bare(tok::TC_DOLLAR_CURLY);
                }
                7 => return self.fallback_lexing(),
                8 => {
                    if self.at(self.cur.cursor) == b':' && self.at(self.cur.cursor + 1) == b'-' {
                        self.cur.cursor += 1;
                        return self.fallback_lexing();
                    }
                    while self.cur.cursor < self.cur.limit {
                        let c = self.at(self.cur.cursor);
                        self.cur.cursor += 1;
                        let stop = match c {
                            b'=' | b'\n' | b'\r' | b'\t' | b';' | b'&' | b'|' | b'^' | b'$' | b'~'
                            | b'(' | b')' | b'{' | b'}' | b'!' | b'"' | b'[' | b']' => true,
                            // ':' is only allowed if it isn't followed by '-'.
                            b':' => self.at(self.cur.cursor) == b'-',
                            _ => false,
                        };
                        if stop {
                            self.cur.cursor -= 1;
                            self.leng = self.cur.cursor - self.text;
                            break;
                        }
                    }
                    self.eat_leading_whitespace();
                    self.eat_trailing_whitespace(None);
                    return self.token_text(tok::TC_VARNAME);
                }
                9 => {
                    self.pop_state();
                    return self.bare(i32::from(b'}'));
                }
                10 => return self.token(tok::BOOL_TRUE, b"1"),
                11 => return self.token(tok::BOOL_FALSE, b""),
                12 => return self.token(tok::NULL_NULL, b""),
                13 => {
                    self.eat_leading_whitespace();
                    self.eat_trailing_whitespace(None);
                    return self.token_text(tok::TC_LABEL);
                }
                14 => {
                    self.cur.state = if self.mode == MODE_RAW { YYC_ST_RAW } else { YYC_ST_VALUE };
                    return self.bare(i32::from(b'='));
                }
                15 => return self.raw_value(),
                16 => return self.token_text(tok::TC_RAW),
                17 => {
                    self.cur.state = YYC_INITIAL;
                    self.lineno += 1;
                    return self.bare(tok::END_OF_LINE);
                }
                18 => return self.token_text(tok::TC_CONSTANT),
                19 => return self.token_text(tok::TC_NUMBER),
                20 | 21 => return self.bare(i32::from(self.at(self.text))),
                22 => {
                    // `=` inside a value triggers an error: give it back and end the line.
                    self.cur.cursor = self.text;
                    self.leng = 0;
                    self.cur.state = YYC_INITIAL;
                    return self.bare(tok::END_OF_LINE);
                }
                23..=25 => return self.token_text(tok::TC_STRING),
                26 => {
                    self.push_state(YYC_ST_DOUBLE_QUOTES);
                    return self.bare(i32::from(b'"'));
                }
                27 => {
                    self.pop_state();
                    return self.bare(i32::from(b'"'));
                }
                28 => return self.double_quoted(),
                29 => return self.token_text(tok::TC_WHITESPACE),
                30 => continue,
                31 => {
                    self.lineno += 1;
                    return self.bare(tok::END_OF_LINE);
                }
                32 => {
                    self.cur.state = YYC_INITIAL;
                    self.lineno += 1;
                    return self.bare(tok::END_OF_LINE);
                }
                33 => {
                    self.cur.state = YYC_INITIAL;
                    return self.bare(tok::END_OF_LINE);
                }
                _ => return self.bare(tok::END),
            }
        }
    }

    /// `fallback_lexing:` of the C scanner: the variable name ends, its fallback begins.
    fn fallback_lexing(&mut self) -> (i32, Sv) {
        self.pop_state();
        self.push_state(YYC_ST_VAR_FALLBACK);
        self.bare(tok::TC_FALLBACK)
    }

    /// The `ST_RAW` value rule: everything up to a comment or the end of the line.
    fn raw_value(&mut self) -> (i32, Sv) {
        let mut semicolon: Option<usize> = None;
        self.eat_leading_whitespace();
        while self.cur.cursor < self.cur.limit {
            match self.at(self.cur.cursor) {
                b'\n' | b'\r' => break,
                b';' => {
                    if semicolon.is_none() {
                        semicolon = Some(self.cur.cursor);
                    }
                    self.cur.cursor += 1;
                }
                b'"' => {
                    if self.at(self.text) == b'"' {
                        semicolon = None;
                    }
                    self.cur.cursor += 1;
                }
                _ => self.cur.cursor += 1,
            }
        }
        self.leng = semicolon.unwrap_or(self.cur.cursor) - self.text;
        self.eat_trailing_whitespace(None);
        if self.leng > 1
            && self.at(self.text) == b'"'
            && self.at(self.text + self.leng - 1) == b'"'
        {
            self.text += 1;
            self.leng -= 2;
        }
        self.token_text(tok::TC_RAW)
    }

    /// The `ST_DOUBLE_QUOTES` content rule: a run up to the closing quote or a `${`.
    fn double_quoted(&mut self) -> (i32, Sv) {
        if self.cur.cursor > self.cur.limit {
            return self.bare(tok::END);
        }
        let limit = self.cur.limit;
        let mut s = self.text;
        while s < limit {
            let c = self.at(s);
            s += 1;
            let stop = match c {
                b'"' => true,
                b'$' => s < limit && self.at(s) == b'{',
                b'\\' => {
                    let mut stop = false;
                    if s < limit {
                        let escaped = self.at(s);
                        s += 1;
                        // A special case for Windows paths, e.g. key="C:\path\"
                        if escaped == b'"' && (s >= limit || matches!(self.at(s), b'\n' | b'\r')) {
                            stop = true;
                        }
                    }
                    stop
                }
                _ => false,
            };
            if stop {
                s -= 1;
                break;
            }
        }
        self.cur.cursor = s;
        self.leng = s - self.text;
        let text = self.text_bytes().to_vec();
        let escaped = self.escape_string(&text, b'"');
        (tok::TC_QUOTED_STRING, Sv { value: Value::Str(escaped), is_number: false })
    }
}
