//! Purpose:
//! Renders a batch of generated cases into one PHP program and parses the per-case output lines back.
//!
//! Called from:
//! - `engine.rs` (batch and solo programs), `minimize.rs` and `main.rs` (`--emit`).
//!
//! Key details:
//! - Each case is a function `cI(int $n)` called inside `try/catch (Throwable)`; the program prints one line
//!   `case I: <dumps>` per case, where `d()` prints `gettype=var_export;` and `e()` prints `!Class:message;`.
//! - `$n` is `$argc`, so the compiler cannot constant-fold a case; the runner executes every program with two
//!   different argument counts, which flips every `($n > 2 ? a : b)` choice.
//! - Output parsing keeps the exact bytes; stray lines are glued to the previous case line, and whatever is
//!   outside the framing (leading lines, an unterminated tail, a repeated case line) is reported, never dropped.

use crate::gen::Case;
use std::collections::BTreeMap;

/// PHP prelude defining the canonical dump helpers.
pub const PRELUDE: &str = "<?php\n\
function d(mixed $v): void { echo gettype($v), '=', str_replace(\"\\n\", ' ', var_export($v, true)), ';'; }\n\
function e(Throwable $e): void { $m = str_replace(\"\\n\", ' ', $e->getMessage()); $p = strstr($m, ', called in', true); echo '!', get_class($e), ':', ($p === false ? $m : $p), ';'; }\n";

/// Position of one case body in a rendered program (1-based lines).
#[derive(Clone, Debug)]
pub struct Span {
    /// Position of the case in the rendered slice.
    pub case_pos: usize,
    /// Line of the first statement.
    pub first_line: usize,
    /// Number of statements (one line each).
    pub count: usize,
}

/// Renders the given cases into a complete PHP program.
pub fn render(cases: &[Case]) -> String {
    render_map(cases).0
}

/// Renders the cases and returns the line span of every case body, so diagnostics can be mapped to statements.
pub fn render_map(cases: &[Case]) -> (String, Vec<Span>) {
    let mut spans = Vec::new();
    let mut out = String::from(PRELUDE);
    for c in cases {
        for d in &c.decls {
            out.push_str(d);
            out.push('\n');
        }
    }
    for (pos, c) in cases.iter().enumerate() {
        out.push_str(&format!("function c{}(int $n): void {{\n", c.index));
        let first_line = out.matches('\n').count() + 1;
        spans.push(Span { case_pos: pos, first_line, count: c.stmts.len() });
        for s in &c.stmts {
            out.push_str("    ");
            out.push_str(s);
            out.push('\n');
        }
        out.push_str("}\n");
    }
    out.push_str("$n = $argc;\n");
    for c in cases {
        out.push_str(&format!(
            "echo 'case {i}: '; try {{ c{i}($n); }} catch (Throwable $t) {{ e($t); }} echo \"\\n\";\n",
            i = c.index
        ));
    }
    (out, spans)
}

/// Program output split along the `case N:` framing, keeping every byte that is outside it.
#[derive(Clone, Debug, Default)]
pub struct Parsed {
    /// `case index -> full line (without the newline)`; stray lines (also empty ones) after a case line are
    /// glued to it, a repeated case line keeps the first.
    pub lines: BTreeMap<u64, Vec<u8>>,
    /// Complete lines printed before the first case line, newline included.
    pub leading: Vec<u8>,
    /// Bytes after the last newline: an unterminated segment.
    pub tail: Vec<u8>,
    /// Cases whose line appears more than once.
    pub repeated: Vec<u64>,
}

impl Parsed {
    /// True when something was printed outside the framing: leading bytes, an unterminated tail or a repeated line.
    pub fn has_anomaly(&self) -> bool {
        !self.leading.is_empty() || !self.tail.is_empty() || !self.repeated.is_empty()
    }
}

/// Parses program output into case lines and the anomalies outside them.
pub fn parse_output(out: &[u8]) -> Parsed {
    let complete_end = out.iter().rposition(|b| *b == b'\n').map(|p| p + 1).unwrap_or(0);
    let mut p = Parsed { tail: out[complete_end..].to_vec(), ..Parsed::default() };
    if complete_end == 0 {
        return p;
    }
    let mut current: Option<u64> = None;
    for line in out[..complete_end - 1].split(|b| *b == b'\n') {
        if let Some(idx) = case_index(line) {
            current = Some(idx);
            if p.lines.contains_key(&idx) {
                p.repeated.push(idx);
            } else {
                p.lines.insert(idx, line.to_vec());
            }
        } else if let Some(c) = current {
            let e = p.lines.get_mut(&c).expect("current case exists");
            e.extend_from_slice(b" <stray> ");
            e.extend_from_slice(line);
        } else {
            p.leading.extend_from_slice(line);
            p.leading.push(b'\n');
        }
    }
    p
}

/// Parses program output into `case index -> full line (without the newline)`; see `parse_output` for what is
/// kept outside the lines.
pub fn parse_lines(out: &[u8]) -> BTreeMap<u64, Vec<u8>> {
    parse_output(out).lines
}

/// Returns the case index when the line starts with `case <digits>: `.
fn case_index(line: &[u8]) -> Option<u64> {
    let rest = line.strip_prefix(b"case ")?;
    let end = rest.iter().position(|b| *b == b':')?;
    std::str::from_utf8(&rest[..end]).ok()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Builds a trivial case for rendering tests.
    fn case(i: u64) -> Case {
        Case { index: i, generator: "t".into(), decls: vec![], stmts: vec!["d($n);".into()], dropped: 0, hash: 0 }
    }

    /// Rendering must define one function and one call per case.
    #[test]
    fn render_has_function_and_call() {
        let p = render(&[case(3), case(4)]);
        assert!(p.contains("function c3(int $n)"));
        assert!(p.contains("c4($n)"));
    }

    /// Complete lines parse by index; an unterminated final line is dropped.
    #[test]
    fn parse_drops_incomplete_tail() {
        let m = parse_lines(b"case 1: a;\ncase 2: b;\ncase 3: par");
        assert_eq!(m.len(), 2);
        assert_eq!(m[&2], b"case 2: b;".to_vec());
    }

    /// Leading lines, an unterminated tail and a repeated case line are reported, not dropped.
    #[test]
    fn parse_reports_output_outside_the_framing() {
        let p = parse_output(b"junk\ncase 1: a;\ncase 1: again;\ncase 2: b;\n\ntail");
        assert_eq!(p.leading, b"junk\n".to_vec());
        assert_eq!(p.tail, b"tail".to_vec());
        assert_eq!(p.repeated, vec![1]);
        assert_eq!(p.lines[&1], b"case 1: a;".to_vec());
        assert!(String::from_utf8_lossy(&p.lines[&2]).contains("<stray>"), "an empty stray line is kept");
        assert!(!parse_output(b"case 1: a;\n").has_anomaly());
    }

    /// Stray lines attach to the previous case line.
    #[test]
    fn parse_glues_stray_lines() {
        let m = parse_lines(b"case 1: a;\nWarning: x\ncase 2: b;\n");
        assert!(String::from_utf8_lossy(&m[&1]).contains("Warning: x"));
    }
}
