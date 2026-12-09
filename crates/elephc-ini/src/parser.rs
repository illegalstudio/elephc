//! Purpose:
//! The INI grammar of php-src (`Zend/zend_ini_parser.y`): bison's LALR driver over the
//! transcribed tables, with the grammar's semantic actions.
//!
//! Called from:
//! - `crate::session`, which owns one parse and turns its callbacks into events.
//!
//! Key details:
//! - The loop is bison's `yacc.c` skeleton: default reductions need no lookahead, errors are
//!   reported with `yysyntax_error`'s "unexpected X, expecting A or B" wording, and a message
//!   lists its expected tokens only when there are at most four of them.
//! - There is no error recovery: the first syntax error ends the parse, as `ini_parse()` does.
//! - `$$ = $1` is the default action of every non-empty rule, so a value keeps the number
//!   mark (`Z_EXTRA`) of its first component unless an action resets it.
//! - Constants resolve through the caller's closure; `${name}` reads the process environment
//!   (`zend_get_configuration_directive` has nothing to read without a php.ini).

use crate::numeric::{atoi, numeric_string, strtoul_base0, Numeric};
use crate::scanner::{Scanner, Sv, MODE_TYPED};
use crate::tables::*;
use crate::value::{Event, OffsetKey, Value};

const YYFINAL: usize = 2;
const YYLAST: i32 = 143;
const YYNTOKENS: i32 = 45;
const YYMAXUTOK: i32 = 273;
const YYPACT_NINF: i32 = -46;
/// Bison's `YYSYMBOL_YYUNDEF`, the symbol of any token number outside the grammar.
const SYMBOL_UNDEF: i32 = 2;

/// `yytname` of the terminals, as `yytnamerr` prints them (quotes of `"..."` names stripped).
const TOKEN_NAMES: [&str; 45] = [
    "end of file", "error", "invalid token", "TC_SECTION", "TC_RAW", "TC_CONSTANT", "TC_NUMBER",
    "TC_STRING", "TC_WHITESPACE", "TC_LABEL", "TC_OFFSET", "TC_DOLLAR_CURLY", "TC_VARNAME",
    "TC_QUOTED_STRING", "TC_FALLBACK", "BOOL_TRUE", "BOOL_FALSE", "NULL_NULL", "END_OF_LINE", "'='",
    "':'", "','", "'.'", "'\"'", "'\\''", "'^'", "'+'", "'-'", "'/'", "'*'", "'%'", "'$'", "'~'",
    "'<'", "'>'", "'?'", "'@'", "'{'", "'}'", "'|'", "'&'", "'!'", "']'", "'('", "')'",
];

/// Everything one parse needs besides the scanner.
pub(crate) struct Parse<'a> {
    pub(crate) scanner: Scanner,
    pub(crate) mode: i64,
    pub(crate) events: Vec<Event>,
    /// Looks a constant name up; `None` leaves the name as the value.
    pub(crate) constant: &'a mut dyn FnMut(&[u8]) -> Option<Vec<u8>>,
}

/// A syntax error as `ini_error()` words it, before the warning wrapper adds the caller's place.
pub(crate) struct SyntaxError {
    pub(crate) message: String,
}

fn bytes(sv: &Sv) -> Vec<u8> {
    match &sv.value {
        Value::Str(s) => s.clone(),
        Value::Int(i) => i.to_string().into_bytes(),
        Value::Float(f) => f.to_string().into_bytes(),
        Value::Bool(true) => b"1".to_vec(),
        Value::Bool(false) | Value::Null => Vec::new(),
    }
}

/// `zend_ini_add_string()`: `op1 . op2`, keeping op1's number mark as `$$ = $1` does.
fn add_string(op1: &Sv, op2: &Sv) -> Sv {
    let mut joined = bytes(op1);
    joined.extend_from_slice(&bytes(op2));
    Sv { value: Value::Str(joined), is_number: op1.is_number }
}

/// `get_int_val()`.
fn int_val(sv: &Sv) -> i32 {
    match &sv.value {
        Value::Int(i) => *i as i32,
        Value::Float(f) => *f as i32,
        Value::Str(s) => atoi(s),
        Value::Bool(b) => i32::from(*b),
        Value::Null => 0,
    }
}

/// `zend_ini_do_op()`.
fn do_op(mode: i64, op: u8, op1: &Sv, op2: Option<&Sv>) -> Value {
    let a = int_val(op1);
    let b = op2.map_or(0, int_val);
    let result = match op {
        b'|' => a | b,
        b'&' => a & b,
        b'^' => a ^ b,
        b'~' => !a,
        b'!' => i32::from(a == 0),
        _ => 0,
    };
    if mode == MODE_TYPED {
        Value::Int(i64::from(result))
    } else {
        Value::Str(result.to_string().into_bytes())
    }
}

/// `normalize_value()`: typed mode turns a number-marked string into an int or float.
fn normalize(mode: i64, sv: &mut Sv) {
    if mode != MODE_TYPED {
        return;
    }
    if sv.is_number {
        if let Value::Str(s) = &sv.value {
            match numeric_string(s, true) {
                Some(Numeric::Long(l)) => sv.value = Value::Int(l),
                Some(Numeric::Double { value, overflow: false }) => sv.value = Value::Float(value),
                _ => {}
            }
        }
    }
}

/// The array key of `name[offset]`: php's numeric rule from `php_simple_ini_parser_cb`.
fn offset_key(name: &[u8]) -> OffsetKey {
    let leading_zero = name.len() > 1 && name[0] == b'0';
    if !leading_zero && name.first().map_or(true, |c| *c <= b'9') {
        if let Some(Numeric::Long(_)) = numeric_string(name, false) {
            return OffsetKey::Int(strtoul_base0(name) as i64);
        }
    }
    OffsetKey::Str(name.to_vec())
}

impl Parse<'_> {
    /// `ini_error()`'s text, "<msg> in <file> on line <n>\n"; strings are scanned as "Unknown".
    fn error_text(&self, message: &str, filename: &str) -> String {
        format!("{message} in {filename} on line {}\n", self.scanner.lineno())
    }

    /// `zend_ini_get_var()`.
    fn get_var(&self, name: &[u8], fallback: Option<&Sv>) -> Sv {
        use std::os::unix::ffi::OsStrExt;
        let from_env = std::ffi::OsStr::from_bytes(name);
        let found = if name.is_empty() || name.contains(&0) { None } else { std::env::var_os(from_env) };
        let value = match (found, fallback) {
            (Some(value), _) => value.as_bytes().to_vec(),
            (None, Some(fallback)) => bytes(fallback),
            (None, None) => Vec::new(),
        };
        Sv { value: Value::Str(value), is_number: false }
    }

    /// `zend_ini_get_constant()`.
    fn get_constant(&mut self, name: &Sv) -> Sv {
        let text = bytes(name);
        if !text.contains(&b':') {
            if let Some(value) = (self.constant)(&text) {
                return Sv { value: Value::Str(value), is_number: name.is_number };
            }
        }
        name.clone()
    }

    /// The semantic action of `rule` over its components `c`.
    fn reduce(&mut self, rule: usize, c: &[Sv], val: &mut Sv) {
        let mode = self.mode;
        match rule {
            4 => self.events.push(Event::Section(bytes(&c[1]))),
            5 => self.events.push(Event::Entry { key: bytes(&c[0]), value: c[2].value.clone() }),
            6 => {
                let sub = bytes(&c[1]);
                self.events.push(Event::Offset {
                    key: offset_key(&bytes(&c[0])),
                    sub: if sub.is_empty() { None } else { Some(sub) },
                    value: c[4].value.clone(),
                });
            }
            // A bare name stores nothing; blank lines and a missing value are empty strings.
            10 | 15 | 17 | 20 | 43 => *val = Sv::empty(),
            11 => {
                *val = c[0].clone();
                normalize(mode, val);
            }
            18 | 19 | 24 | 25 | 30 | 31 => *val = add_string(&c[0], &c[1]),
            26 | 32 => *val = add_string(&c[0], &c[2]),
            23 | 29 | 39 => *val = c[1].clone(),
            34 | 35 | 36 => {
                let op = [b'|', b'&', b'^'][rule - 34];
                val.value = do_op(mode, op, &c[0], Some(&c[2]));
            }
            37 => val.value = do_op(mode, b'~', &c[1], None),
            38 => val.value = do_op(mode, b'!', &c[1], None),
            40 => *val = self.get_var(&bytes(&c[1]), None),
            41 => *val = self.get_var(&bytes(&c[1]), Some(&c[3])),
            49 => *val = self.get_constant(&c[0]),
            51 => {
                *val = c[0].clone();
                val.is_number = true;
            }
            _ => {}
        }
    }

    /// Runs the parse; the first syntax error ends it.
    pub(crate) fn run(&mut self, filename: &str) -> Result<(), SyntaxError> {
        let mut states: Vec<usize> = vec![0];
        let mut vals: Vec<Sv> = vec![Sv::empty()];
        let mut lookahead: Option<(i32, Sv)> = None;
        loop {
            let state = *states.last().expect("state stack never empties");
            if state == YYFINAL {
                return Ok(());
            }
            let mut rule = 0usize;
            let mut decided = false;
            let pact = i32::from(YYPACT[state]);
            if pact != YYPACT_NINF {
                if lookahead.is_none() {
                    lookahead = Some(self.scanner.lex());
                }
                let id = lookahead.as_ref().map_or(0, |l| l.0);
                let symbol = if id <= 0 {
                    0
                } else if id <= YYMAXUTOK {
                    i32::from(YYTRANSLATE[id as usize])
                } else {
                    SYMBOL_UNDEF
                };
                let index = pact + symbol;
                if (0..=YYLAST).contains(&index) && i32::from(YYCHECK[index as usize]) == symbol {
                    let action = i32::from(YYTABLE[index as usize]);
                    if action > 0 {
                        // Shift the lookahead.
                        let (_, sv) = lookahead.take().expect("a lookahead was read");
                        states.push(action as usize);
                        vals.push(sv);
                        continue;
                    }
                    rule = (-action) as usize;
                    decided = true;
                }
            }
            if !decided {
                rule = YYDEFACT[state] as usize;
            }
            if rule == 0 {
                let message = self.syntax_error(state, lookahead.as_ref().map(|l| l.0));
                return Err(SyntaxError { message: self.error_text(&message, filename) });
            }
            let len = YYR2[rule] as usize;
            let base = vals.len() - len;
            let mut val = if len > 0 { vals[base].clone() } else { Sv::empty() };
            let children: Vec<Sv> = vals[base..].to_vec();
            self.reduce(rule, &children, &mut val);
            states.truncate(states.len() - len);
            vals.truncate(base);
            let lhs = (i32::from(YYR1[rule]) - YYNTOKENS) as usize;
            let top = *states.last().expect("state stack never empties") as i32;
            let goto_index = i32::from(YYPGOTO[lhs]) + top;
            let next = if (0..=YYLAST).contains(&goto_index) && i32::from(YYCHECK[goto_index as usize]) == top {
                YYTABLE[goto_index as usize] as usize
            } else {
                YYDEFGOTO[lhs] as usize
            };
            states.push(next);
            vals.push(val);
        }
    }

    /// `yysyntax_error()` with bison's `YYARGS_MAX` of five (one unexpected, four expected).
    fn syntax_error(&self, state: usize, lookahead: Option<i32>) -> String {
        let Some(id) = lookahead else {
            return "syntax error".to_string();
        };
        let unexpected = if id <= 0 {
            0
        } else if id <= YYMAXUTOK {
            i32::from(YYTRANSLATE[id as usize])
        } else {
            SYMBOL_UNDEF
        };
        let mut expected: Vec<i32> = Vec::new();
        let mut too_many = false;
        let pact = i32::from(YYPACT[state]);
        if pact != YYPACT_NINF {
            let begin = if pact < 0 { -pact } else { 0 };
            let limit = YYLAST - pact + 1;
            let end = limit.min(YYNTOKENS);
            for x in begin..end {
                if i32::from(YYCHECK[(x + pact) as usize]) == x && x != 1 {
                    if expected.len() == 4 {
                        too_many = true;
                        break;
                    }
                    expected.push(x);
                }
            }
        }
        if too_many {
            expected.clear();
        }
        let mut message = format!("syntax error, unexpected {}", TOKEN_NAMES[unexpected as usize]);
        for (i, symbol) in expected.iter().enumerate() {
            message.push_str(if i == 0 { ", expecting " } else { " or " });
            message.push_str(TOKEN_NAMES[*symbol as usize]);
        }
        message
    }
}
