//! Purpose:
//! Builds the end-of-run summary: counts per class and generator, refusal rates, the top refusals, php-invalid
//! reasons, the saved findings, the findings that could not be saved and, with a baseline, the new and gone entries.
//!
//! Called from:
//! - `main.rs`, which prints the text.
//!
//! Key details:
//! - The table has one column per class; `unconfirmed` counts suspects of a `--min-budget 0` run and is never
//!   mixed into `mismatch` or `crash`. With a baseline a `known` column is added at the end of every row.
//! - With a baseline the summary ends with the counts of new / known / gone entries, then `NEW ...` lines (with
//!   where each was saved) and `GONE ...` lines (baseline entries no case of the run produced). CI greps both prefixes.

use crate::baseline::Baseline;
use crate::engine::{Counts, Stats};
use crate::status::new_entries;
use std::fmt::Write;

/// Appends `line` and a newline to `o` (writing to a `String` cannot fail).
fn put(o: &mut String, line: &str) {
    o.push_str(line);
    o.push('\n');
}

/// One row of the summary table; `known` is the optional last column.
fn row(name: &str, c: &Counts, known: bool) -> String {
    let mut s = format!(
        "{:<10} {:>9} {:>8} {:>11} {:>10} {:>6} {:>8} {:>6} {:>10} {:>12} {:>8} {:>11} {:>9} {:>12}",
        name,
        c.identical,
        c.mismatch,
        c.unconfirmed,
        c.batch_only,
        c.crash,
        c.timeout,
        c.stderr,
        c.compiler_crash,
        c.compiler_timeout,
        c.refused,
        c.php_invalid,
        c.salvaged,
        c.refused_stmts
    );
    if known {
        let _ = write!(s, " {:>6}", c.known);
    }
    s
}

/// The end-of-run summary. `baseline` is the run's baseline; `complete` is false when the run ended early
/// (a finding without `--keep-going`, an I/O error), in which case gone entries cannot be told from unreached ones.
pub fn summary(st: &Stats, baseline: Option<&Baseline>, complete: bool) -> String {
    let mut o = String::from("\n=== summary ===\n");
    let with_known = baseline.is_some();
    let mut head = format!(
        "{:<10} {:>9} {:>8} {:>11} {:>10} {:>6} {:>8} {:>6} {:>10} {:>12} {:>8} {:>11} {:>9} {:>12}",
        "generator", "identical", "mismatch", "unconfirmed", "batch-only", "crash", "timeout", "stderr", "comp-crash", "comp-timeout", "refused", "php-invalid", "salvaged", "refused-stmt"
    );
    if with_known {
        let _ = write!(head, " {:>6}", "known");
    }
    put(&mut o, &head);
    let mut tot = Counts::default();
    for (g, c) in &st.by_gen {
        put(&mut o, &row(g, c, with_known));
        tot.identical += c.identical;
        tot.mismatch += c.mismatch;
        tot.unconfirmed += c.unconfirmed;
        tot.batch_only += c.batch_only;
        tot.crash += c.crash;
        tot.timeout += c.timeout;
        tot.stderr += c.stderr;
        tot.compiler_crash += c.compiler_crash;
        tot.compiler_timeout += c.compiler_timeout;
        tot.refused += c.refused;
        tot.php_invalid += c.php_invalid;
        tot.salvaged += c.salvaged;
        tot.refused_stmts += c.refused_stmts;
        tot.known += c.known;
    }
    put(&mut o, &row("total", &tot, with_known));
    for (g, c) in &st.by_gen {
        let n = c.identical + c.mismatch + c.unconfirmed + c.batch_only + c.crash + c.timeout + c.stderr + c.compiler_crash + c.compiler_timeout + c.refused + c.php_invalid + c.known_judged;
        if n > 0 {
            put(&mut o, &format!("refusal rate {g}: {:.1}% of {n} cases refused whole; {} cases ran after dropping refused statements ({} statements dropped)", 100.0 * c.refused as f64 / n as f64, c.salvaged, c.refused_stmts));
        }
    }
    let mut r: Vec<_> = st.refusals.iter().collect();
    r.sort_by(|a, b| b.1.cmp(a.1));
    put(&mut o, "top refusals:");
    for (m, n) in r.into_iter().take(10) {
        put(&mut o, &format!("  {n:>5}  {m}"));
    }
    if !st.invalid.is_empty() {
        put(&mut o, "php-invalid reasons (generator bugs):");
        for (m, n) in &st.invalid {
            put(&mut o, &format!("  {n:>5}  {m}"));
        }
    }
    put(&mut o, "saved findings:");
    for s in &st.saved {
        put(&mut o, &format!("  {s}"));
    }
    if !st.save_errors.is_empty() {
        put(&mut o, "findings that could NOT be saved:");
        for e in &st.save_errors {
            put(&mut o, &format!("  {e}"));
        }
    }
    if let Some(b) = baseline {
        baseline_section(&mut o, st, b, complete);
    }
    o
}

/// Appends the baseline comparison to `o`: counts, then the new entries and the gone entries.
fn baseline_section(o: &mut String, st: &Stats, baseline: &Baseline, complete: bool) {
    let gone: Vec<_> = baseline.iter().filter(|(k, _)| !st.entries.contains_key(*k)).collect();
    let known = st.entries.values().filter(|e| e.known).count();
    let gone_text = if complete { gone.len().to_string() } else { "not computed (the run ended early)".to_string() };
    put(o, &format!("baseline: {} new, {known} known, {gone_text} gone", new_entries(st)));
    for (k, e) in st.entries.iter().filter(|(_, e)| !e.known) {
        let at = st.saved_for.get(&e.case).map(|d| d.join(", ")).unwrap_or_else(|| "not saved".to_string());
        put(o, &format!("NEW {k} {} -> {at}", e.comment()));
    }
    if complete {
        for (k, comment) in gone {
            put(o, &format!("GONE {k}  # {comment}"));
        }
    }
}
