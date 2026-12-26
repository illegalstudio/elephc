//! Purpose: retain byte locations while excluding trivia and disabled code.
//! Called from: contract and ownership rules, including incomplete fixture fragments.
//! Key details: rustc_lexer accepts fragments. syn separately checks complete Rust files.

use rustc_lexer::{LiteralKind as L, TokenKind as K};
use std::ops::Range;

#[derive(Clone, Copy, Debug)]
pub struct Token<'a> {
    pub text: &'a str,
    pub start: usize,
    pub end: usize,
}
pub struct Scan<'a> {
    pub source: &'a str,
    pub tokens: Vec<Token<'a>>,
    pub literals: Vec<Range<usize>>,
    pub comments: Vec<Range<usize>>,
    pub pairs: Vec<usize>,
    pub error: bool,
}

/// Blank complete token ranges without shifting diagnostics.
pub fn mask(source: &str, ranges: impl IntoIterator<Item = Range<usize>>) -> String {
    let mut v = source.as_bytes().to_vec();
    for r in ranges {
        for c in &mut v[r] {
            if *c != b'\n' {
                *c = b' '
            }
        }
    }
    String::from_utf8(v).unwrap()
}

/// Evaluate only compile-time predicates whose result is target independent.
fn cfg(w: &[&str]) -> Option<bool> {
    match w {
        ["test" | "false"] => Some(false),
        ["true"] => Some(true),
        [op, "(", args @ .., ")"] => {
            let vals = arguments(args).into_iter().map(cfg).collect::<Vec<_>>();
            match (*op, vals.as_slice()) {
                ("not", [v]) => v.map(|v| !v),
                ("all" | "any", _) => {
                    let value = *op == "any";
                    if vals.contains(&Some(value)) {
                        Some(value)
                    } else if vals.contains(&None) {
                        None
                    } else {
                        Some(!value)
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }
}

/// Split on commas at this nesting level.
fn arguments<'a>(w: &'a [&'a str]) -> Vec<&'a [&'a str]> {
    let (mut a, mut depth, mut out) = (0, 0, vec![]);
    for (i, x) in w.iter().enumerate() {
        match *x {
            "(" => depth += 1,
            ")" => depth -= 1,
            "," if depth == 0 => {
                out.push(&w[a..i]);
                a = i + 1
            }
            _ => (),
        }
    }
    if a < w.len() {
        out.push(&w[a..])
    }
    out
}

/// Only strip cfg_attr when its condition is certain.
fn excluded(w: &[&str]) -> bool {
    match w {
        ["test"] => true,
        ["cfg", "(", inner @ .., ")"] => cfg(inner) == Some(false),
        ["cfg_attr", "(", inner @ .., ")"] => {
            let args = arguments(inner);
            args.len() > 1 && cfg(args[0]) == Some(true) && args[1..].iter().any(|a| excluded(a))
        }
        _ => false,
    }
}
impl<'a> Scan<'a> {
    /// Collect matching delimiters once, ignoring punctuation inside comments and literals.
    pub fn new(source: &'a str) -> Self {
        let mut s = Self {
            source,
            tokens: vec![],
            literals: vec![],
            comments: vec![],
            pairs: vec![],
            error: false,
        };
        let mut stack = vec![];
        let mut start = 0;
        for tok in rustc_lexer::tokenize(source) {
            let end = start + tok.len;
            let part = &source[start..end];
            let range = start..end;
            match tok.kind {
                K::Whitespace => (),
                K::LineComment => s.comments.push(range),
                K::BlockComment { terminated } => {
                    s.error |= !terminated;
                    s.comments.push(range)
                }
                K::Literal { kind, .. }
                    if matches!(
                        kind,
                        L::Char { .. }
                            | L::Byte { .. }
                            | L::Str { .. }
                            | L::ByteStr { .. }
                            | L::RawStr { .. }
                            | L::RawByteStr { .. }
                    ) =>
                {
                    s.error |= matches!(
                        kind,
                        L::Str { terminated: false }
                            | L::ByteStr { terminated: false }
                            | L::RawStr {
                                terminated: false,
                                ..
                            }
                            | L::RawByteStr {
                                terminated: false,
                                ..
                            }
                    );
                    s.literals.push(range)
                }
                _ => {
                    let i = s.tokens.len();
                    if part == ":" && s.tokens.last().is_some_and(|t| t.text == ":" && t.end == start) {
                        let last = s.tokens.last_mut().unwrap();
                        last.text = "::";
                        last.end = end;
                    } else {
                        s.pairs.push(i);
                        match part {
                            "(" | "[" | "{" => stack.push(i),
                            ")" | "]" | "}" => {
                                if let Some(j) = stack.pop() {
                                    s.pairs[j] = i
                                }
                            }
                            _ => (),
                        }
                        s.tokens.push(Token {
                            text: part.strip_prefix("r#").unwrap_or(part),
                            start,
                            end,
                        });
                    }
                }
            }
            start = end;
        }
        s
    }
    /// Remove comments and literals together for identifier-only matching.
    pub fn code(&self) -> String {
        mask(self.source, self.comments.iter().chain(&self.literals).cloned())
    }
    /// Remove disabled items including headers containing arrays and generics.
    pub fn production(&self) -> String {
        if !self.source.contains('#') {
            return self.source.to_owned();
        }
        let w: Vec<_> = self.tokens.iter().map(|t| t.text).collect();
        let mut spans = vec![];
        for i in 0..w.len() {
            if w[i] != "#" || w.get(i + 1) != Some(&"[") {
                continue;
            }
            let close = self.pairs[i + 1];
            if close <= i + 2 || !excluded(&w[i + 2..close]) {
                continue;
            }
            let mut j = close + 1;
            while j < w.len() && !matches!(w[j], "{" | ";") {
                j = self.pairs[j] + 1
            }
            if j < w.len() {
                spans.push(self.tokens[i].start..self.tokens[self.pairs[j]].end)
            }
        }
        mask(self.source, spans)
    }
    /// Remove unevaluated macros and obvious dead statements from positive requirements.
    pub fn executable(&self) -> String {
        let w: Vec<_> = self.tokens.iter().map(|t| t.text).collect();
        let mut spans = vec![];
        let mut i = 0;
        while i < w.len() {
            let mut a = i;
            let mut b = None;
            match w[i] {
                "stringify"
                | "debug_assert"
                | "debug_assert_eq"
                | "debug_assert_ne"
                | "debug_assert_matches"
                    if w.get(i + 1) == Some(&"!") =>
                {
                    b = self.pairs.get(i + 2).copied()
                }
                "if" if i + 1 < w.len() => {
                    let neg = w[i + 1] == "!";
                    let k = i + 1 + neg as usize;
                    if k >= w.len() {
                        break;
                    }
                    let j = if w[k..].starts_with(&["cfg", "!", "("]) {
                        self.pairs[k + 2] + 1
                    } else {
                        self.pairs[k] + 1
                    };
                    let mut pred = &w[k..j];
                    while let ["(", inner @ .., ")"] = pred {
                        pred = inner
                    }
                    if pred.starts_with(&["cfg", "!"]) {
                        pred = &pred[2..];
                        if let ["(", args @ .., ")"] = pred {
                            pred = args
                        }
                    }
                    if cfg(pred) == Some(neg) && w.get(j) == Some(&"{") {
                        b = Some(self.pairs[j])
                    }
                }
                "return" | "continue" | "break" if i > 0 && matches!(w[i - 1], "{" | ";") => {
                    let mut j = i + 1;
                    while j < w.len() && !matches!(w[j], ";" | "}") {
                        j = self.pairs[j] + 1
                    }
                    if w.get(j) == Some(&";") {
                        a = j + 1;
                        j = a;
                        while j < w.len() && w[j] != "}" {
                            j = self.pairs[j] + 1
                        }
                        if j > a {
                            b = Some(j - 1)
                        }
                    }
                }
                _ => (),
            }
            if let Some(end) = b {
                spans.push(self.tokens[a].start..self.tokens[end].end);
                i = end + 1
            } else {
                i += 1
            }
        }
        mask(self.source, spans)
    }
    /// Associate calls with the smallest enclosing function including nested helpers.
    pub fn functions(&self) -> Vec<(&'a str, Range<usize>)> {
        let mut out = vec![];
        for (i, pair) in self.tokens.windows(2).enumerate() {
            if pair[0].text != "fn" || pair[1].text == "(" {
                continue;
            }
            let mut j = i + 2;
            while j < self.tokens.len() && !matches!(self.tokens[j].text, "{" | ";") {
                j = self.pairs[j] + 1
            }
            if j < self.tokens.len() && self.tokens[j].text == "{" && self.pairs[j] > j {
                out.push((pair[1].text, self.tokens[j].end..self.tokens[self.pairs[j]].start))
            }
        }
        out.sort_by_key(|(_, r)| r.len());
        out
    }
}

/// Count closing delimiters followed by a comma in a nested concat! expression.
pub fn exits(gap: &str) -> Option<usize> {
    let (mut comma, mut closed) = (false, 0);
    for c in gap.chars().filter(|c| !c.is_whitespace()) {
        match c {
            ',' if !comma => comma = true,
            ')' | '}' | ']' => {
                closed += 1;
                comma = false
            }
            _ => return None,
        }
    }
    comma.then_some(closed)
}

/// Fold adjacent static concat! operands and decode escaped assembler names.
pub fn strings(scan: &Scan, clean: &str) -> Vec<(String, usize)> {
    let mut out: Vec<(String, usize)> = vec![];
    let (mut last, mut depth) = (0, 0);
    for r in &scan.literals {
        let lit = &clean[r.clone()];
        let Some(q) = lit.find('"') else { continue };
        let Some(z) = lit.rfind('"').filter(|z| *z > q) else {
            continue;
        };
        let body = &lit[q + 1..z];
        let value = if body.contains('\\') && !lit[..q].contains('r') {
            syn::parse_str::<syn::LitStr>(&lit[q..=z])
                .map(|s| s.value())
                .unwrap_or_else(|_| body.to_owned())
        } else {
            body.to_owned()
        };
        let gap = &clean[last..r.start];
        let nested = rx!(r"(?:\bconcat\s*!\s*[(\[{]\s*)+$").find(gap);
        let n = nested.map_or(0, |m| m.as_str().matches("concat").count());
        if let Some(x) = exits(&gap[..nested.map_or(gap.len(), |m| m.start())]).filter(|x| *x < depth) {
            out.last_mut().unwrap().0.push_str(&value);
            depth += n;
            depth -= x;
        } else {
            out.push((value, r.start + q + 1));
            depth = n
        }
        last = r.end;
    }
    out
}
