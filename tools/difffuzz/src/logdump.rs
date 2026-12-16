//! Purpose:
//! Prints what a run saved so that a job log alone is enough to act on it: the saved files of the new baseline
//! entries (`--print-new N`) and the proposed baseline file (`--print-baseline`).
//!
//! Called from:
//! - `main.rs`, which appends the text to the end-of-run output.
//!
//! Key details:
//! - It reads the files the run saved and never runs anything. Each file is capped (`MAX_LINES` lines and
//!   `MAX_BYTES` bytes) and a line says how much was cut.
//! - Entries are printed in the order of the `NEW` lines of the summary (the order of `Stats::entries`).
//! - With `github` set (`--github-log`) every dump and the baseline block is wrapped in `::group::` / `::endgroup::`
//!   lines, and a content line that GitHub would read as a workflow command gets a leading space. Without it the
//!   output has no GitHub syntax.
//! - The baseline block is delimited by `BEGIN_MARK` / `END_MARK`; neither can be a line of a baseline file.

use crate::engine::Stats;
use std::fmt::Write;
use std::path::Path;

/// Most lines printed for one saved file.
pub const MAX_LINES: usize = 200;
/// Most bytes printed for one saved file.
pub const MAX_BYTES: usize = 16 * 1024;
/// First line of the printed baseline.
pub const BEGIN_MARK: &str = "----- BEGIN difffuzz baseline -----";
/// Last line of the printed baseline.
pub const END_MARK: &str = "----- END difffuzz baseline -----";
/// Title prefix of the log group of one new finding.
pub const FINDING_GROUP: &str = "difffuzz new finding";
/// Title of the log group of the proposed baseline.
pub const BASELINE_GROUP: &str = "difffuzz proposed baseline";

/// The files of a saved finding directory, in print order.
const FILES: [&str; 4] = ["case.php", "php.out", "elephc.out", "note.txt"];

/// The first `MAX_LINES` lines and `MAX_BYTES` bytes of `text`, followed by a line saying how much was cut.
pub fn capped(text: &str) -> String {
    let total_lines = text.lines().count();
    let mut end = 0usize;
    let mut lines = 0usize;
    for line in text.split_inclusive('\n') {
        if lines == MAX_LINES || end + line.len() > MAX_BYTES {
            break;
        }
        end += line.len();
        lines += 1;
    }
    if end == text.len() {
        return text.to_string();
    }
    let mut out = text[..end].to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    let _ = writeln!(out, "[cut: showing {lines} of {total_lines} lines and {end} of {} bytes]", text.len());
    out
}

/// Appends `text` to `o` line by line; with `github`, a line GitHub would take for a workflow command is indented.
fn push_content(o: &mut String, text: &str, github: bool) {
    for line in text.split_inclusive('\n') {
        if github && (line.starts_with("::") || line.starts_with("##[")) {
            o.push(' ');
        }
        o.push_str(line);
    }
    if !text.is_empty() && !text.ends_with('\n') {
        o.push('\n');
    }
}

/// Appends one labelled, capped file to `o`; a file that cannot be read is said so.
fn push_file(o: &mut String, label: &str, path: &Path, github: bool) {
    let _ = writeln!(o, "--- {label} ---");
    match std::fs::read(path) {
        Ok(bytes) => {
            let text = String::from_utf8_lossy(&bytes);
            if text.is_empty() {
                o.push_str("(empty)\n");
            } else {
                push_content(o, &capped(&text), github);
            }
        }
        Err(e) => {
            let _ = writeln!(o, "(cannot read {}: {e})", path.display());
        }
    }
}

/// Opens a log group (`::group::`) when `github` is set, else prints the title as a plain line.
fn open_group(o: &mut String, title: &str, github: bool) {
    if github {
        let _ = writeln!(o, "::group::{title}");
    } else {
        let _ = writeln!(o, "=== {title} ===");
    }
}

/// Closes the group opened by `open_group`.
fn close_group(o: &mut String, github: bool) {
    if github {
        o.push_str("::endgroup::\n");
    }
}

/// The saved files of at most `limit` new entries, then a line saying how many were not printed. Empty when
/// `limit` is 0 or nothing is new.
pub fn new_findings(st: &Stats, limit: usize, github: bool) -> String {
    let new: Vec<_> = st.entries.iter().filter(|(_, e)| !e.known).collect();
    if limit == 0 || new.is_empty() {
        return String::new();
    }
    let mut o = String::new();
    for (key, e) in new.iter().take(limit) {
        let title = format!("{FINDING_GROUP}: {key} {}", e.comment());
        open_group(&mut o, &title, github);
        let dirs = st.saved_for.get(&e.case).cloned().unwrap_or_default();
        if dirs.is_empty() {
            o.push_str("not saved: nothing to print\n");
        }
        for d in &dirs {
            let path = Path::new(d);
            let _ = writeln!(o, "saved as {d}");
            if path.is_dir() {
                for name in FILES {
                    let label = if name == "elephc.out" && key.starts_with("refused ") { "elephc.out (the compiler's diagnostic)" } else { name };
                    push_file(&mut o, label, &path.join(name), github);
                }
            } else {
                push_file(&mut o, "case.php", path, github);
            }
        }
        close_group(&mut o, github);
    }
    if new.len() > limit {
        let _ = writeln!(o, "{} more new entries not printed (--print-new {limit}); they are in the NEW lines of the summary", new.len() - limit);
    }
    o
}

/// The proposed baseline `text` between the two marker lines, as a log group when `github` is set.
pub fn baseline_block(text: &str, github: bool) -> String {
    let mut o = String::new();
    open_group(&mut o, BASELINE_GROUP, github);
    let _ = writeln!(o, "{BEGIN_MARK}");
    push_content(&mut o, text, false);
    let _ = writeln!(o, "{END_MARK}");
    close_group(&mut o, github);
    o
}

/// The text between the marker lines of `output` (what an author copies from the log), when the block is there.
#[cfg(test)]
pub fn extract_block(output: &str) -> Option<String> {
    let mut lines = output.lines().skip_while(|l| *l != BEGIN_MARK).skip(1);
    let mut text = String::new();
    for l in lines.by_ref() {
        if l == END_MARK {
            return Some(text);
        }
        text.push_str(l);
        text.push('\n');
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A short text is returned as is.
    #[test]
    fn short_text_is_not_cut() {
        assert_eq!(capped("a\nb\n"), "a\nb\n");
        assert_eq!(capped(""), "");
    }

    /// More than `MAX_LINES` lines are cut and the cut line says how much.
    #[test]
    fn long_text_is_cut_by_lines() {
        let text: String = (0..MAX_LINES + 50).map(|i| format!("l{i}\n")).collect();
        let c = capped(&text);
        assert_eq!(c.lines().count(), MAX_LINES + 1);
        assert!(c.lines().last().unwrap().starts_with(&format!("[cut: showing {MAX_LINES} of {} lines", MAX_LINES + 50)), "{c}");
    }

    /// A text over `MAX_BYTES` is cut at a line boundary, also when it is one huge line.
    #[test]
    fn long_text_is_cut_by_bytes() {
        let text = "x".repeat(MAX_BYTES * 2);
        let c = capped(&text);
        assert!(c.len() < 200, "{}", c.len());
        assert!(c.contains(&format!("0 of 1 lines and 0 of {} bytes", MAX_BYTES * 2)), "{c}");
        let many: String = (0..MAX_LINES).map(|_| format!("{}\n", "y".repeat(100))).collect();
        let c = capped(&many);
        assert!(c.len() <= MAX_BYTES + 100 && c.contains("[cut: showing 162 of 200 lines"), "{c}");
    }

    /// With `github`, a content line that would be a workflow command is indented; without it nothing changes.
    #[test]
    fn workflow_commands_in_content_are_defused() {
        let mut a = String::new();
        push_content(&mut a, "::error::x\nok\n##[debug]y\n", true);
        assert_eq!(a, " ::error::x\nok\n ##[debug]y\n");
        let mut b = String::new();
        push_content(&mut b, "::error::x\n", false);
        assert_eq!(b, "::error::x\n");
    }

    /// The block holds the text between the markers and `extract_block` returns it.
    #[test]
    fn block_round_trips() {
        let b = baseline_block("# h\nmismatch 0123456789abcdef  # c\n", false);
        assert!(b.contains(BEGIN_MARK) && !b.contains("::group::"), "{b}");
        assert_eq!(extract_block(&format!("before\n{b}after\n")).unwrap(), "# h\nmismatch 0123456789abcdef  # c\n");
        assert!(baseline_block("x\n", true).starts_with("::group::difffuzz proposed baseline\n"));
    }
}
