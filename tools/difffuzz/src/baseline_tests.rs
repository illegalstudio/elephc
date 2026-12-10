//! Purpose:
//! Tests of the baseline of known differences, run through the command line against fake `php` and `elephc`
//! scripts: known and new entries, the exit status, `--write-baseline` and the summary text.
//!
//! Called from:
//! - `main.rs` under `cfg(test)`.
//!
//! Key details:
//! - The fake binary runs the real php and rewrites the case lines of chosen cases, so a test decides exactly
//!   which cases differ and how (`mutate`). Cases come from the `values` generator, seed 1, indices 0..4.
//! - Real php is required (see `testkit::require_php`); the compiler is always a fake.

use crate::run_collecting;
use crate::testkit::{require_php, Fake, Spec};
use std::path::PathBuf;

/// A fake binary: the real php, then `sed` with the given expressions over its output.
fn mutate(sed: &str) -> Spec {
    let bin = format!(
        "#!/bin/bash\nset -o pipefail\n{} -n -d display_errors=stderr -d error_reporting=-1 \"$0.php\" \"$@\" | sed {sed}\n",
        require_php()
    );
    Spec { bin_all: bin, ..Spec::default() }
}

/// Sed expressions appending `MUT` to the line of each listed case (a mismatch).
fn mismatch_of(cases: &[u64]) -> Spec {
    mutate(&cases.iter().map(|c| format!("-e 's/^case {c}:/case {c}: MUT/'")).collect::<Vec<_>>().join(" "))
}

/// The result of one command line.
struct Run {
    /// Exit status.
    code: i32,
    /// The summary text.
    summary: String,
    /// The output directory of the run.
    out: PathBuf,
}

impl Run {
    /// Names of the entries of the output directory, sorted.
    fn saved_dirs(&self) -> Vec<String> {
        let mut v: Vec<String> = std::fs::read_dir(&self.out).map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().to_string()).collect()).unwrap_or_default();
        v.sort();
        v
    }
}

/// Runs four `values` cases in one batch with a fresh output directory named `tag`.
fn go(fake: &Fake, tag: &str, extra: &[&str]) -> Run {
    let out = fake.dir.join(format!("out-{tag}"));
    let mut args: Vec<String> = ["--seed", "1", "--cases", "4", "--batch", "4", "--gen", "values", "--jobs", "1", "--keep-going", "--min-budget", "2"].map(String::from).to_vec();
    args.extend(["--elephc", &fake.dir.join("elephc").display().to_string(), "--php", &fake.dir.join("php").display().to_string()].map(String::from));
    args.extend(["--out", &out.display().to_string()].map(String::from));
    args.extend(extra.iter().map(|s| s.to_string()));
    let mut summary = String::new();
    let code = run_collecting(&args, &mut summary);
    Run { code, summary, out }
}

/// Path of a file in the fake's directory, as a string.
fn path(fake: &Fake, name: &str) -> String {
    fake.dir.join(name).display().to_string()
}

/// The entry lines of a baseline file (header comments removed).
fn entries(file: &str) -> Vec<String> {
    std::fs::read_to_string(file).unwrap().lines().filter(|l| !l.starts_with('#') && !l.is_empty()).map(String::from).collect()
}

/// Writes the baseline of a run where cases 1 and 3 differ and returns its path.
fn baseline_of_1_and_3(fake: &Fake) -> String {
    fake.install(&mismatch_of(&[1, 3]));
    let b = path(fake, "known.txt");
    let r = go(fake, "seed-baseline", &["--write-baseline", &b]);
    assert_eq!(r.code, 1, "{}", r.summary);
    assert_eq!(entries(&b).len(), 2);
    b
}

/// A run where every difference is in the baseline exits 0, saves nothing, and spends no solo confirmation.
#[test]
fn all_known_exits_0_saves_nothing_and_skips_confirmation() {
    let fake = Fake::new("b-known");
    let b = baseline_of_1_and_3(&fake);
    let log = path(&fake, "builds.log");
    fake.install(&Spec { build: format!("echo x >> {log}"), ..mismatch_of(&[1, 3]) });
    let r = go(&fake, "known", &["--baseline", &b]);
    assert_eq!(r.code, 0, "{}", r.summary);
    assert!(r.saved_dirs().is_empty(), "{:?}", r.saved_dirs());
    assert!(r.summary.contains("baseline: 0 new, 2 known, 0 gone"), "{}", r.summary);
    assert_eq!(std::fs::read_to_string(&log).unwrap().lines().count(), 1, "one batch build and no solo compile");
    let total = r.summary.lines().find(|l| l.starts_with("total")).unwrap();
    assert!(total.trim_end().ends_with(" 2"), "known column: {total}");
}

/// One new mismatch among known ones exits 1, saves only the new one and the summary names it.
#[test]
fn one_new_mismatch_among_known_ones_exits_1() {
    let fake = Fake::new("b-new");
    let b = baseline_of_1_and_3(&fake);
    fake.install(&mismatch_of(&[1, 2, 3]));
    let r = go(&fake, "new", &["--baseline", &b]);
    assert_eq!(r.code, 1, "{}", r.summary);
    assert_eq!(r.saved_dirs(), vec!["mismatch-1-2".to_string()], "{}", r.summary);
    assert!(r.summary.contains("baseline: 1 new, 2 known, 0 gone"), "{}", r.summary);
    let new: Vec<_> = r.summary.lines().filter(|l| l.starts_with("NEW ")).collect();
    assert_eq!(new.len(), 1, "{}", r.summary);
    assert!(new[0].starts_with("NEW mismatch ") && new[0].contains("seed=1 case=2 gen=values") && new[0].contains("mismatch-1-2"), "{}", new[0]);
}

/// A known case whose class changed (mismatch in the file, crash in the run) is new.
#[test]
fn known_case_with_another_class_is_new() {
    let fake = Fake::new("b-class");
    let b = baseline_of_1_and_3(&fake);
    fake.install(&mutate("-e 's/^case 3:/case 3: MUT/' -e '/^case 1:/,$d'"));
    let r = go(&fake, "class", &["--baseline", &b]);
    assert_eq!(r.code, 1, "{}", r.summary);
    assert!(r.summary.lines().any(|l| l.starts_with("NEW crash ") && l.contains("case=1")), "{}", r.summary);
    assert!(r.summary.contains("1 gone"), "the mismatch entry of case 1 is gone: {}", r.summary);
}

/// A newly refused case is new with `--baseline` and saved as `refused-<seed>-<case>`; without it, nothing is saved.
#[test]
fn newly_refused_case_is_new_only_with_a_baseline() {
    let fake = Fake::new("b-refused");
    let empty = path(&fake, "empty.txt");
    std::fs::write(&empty, "").unwrap();
    fake.install(&Spec { build: "if grep -q 'function c2(' \"$f\"; then echo 'error: no way' >&2; exit 1; fi".into(), ..Spec::default() });
    let with = go(&fake, "with", &["--baseline", &empty]);
    assert_eq!(with.code, 1, "{}", with.summary);
    assert_eq!(with.saved_dirs(), vec!["refused-1-2".to_string()], "{}", with.summary);
    let dir = with.out.join("refused-1-2");
    assert!(std::fs::read_to_string(dir.join("case.php")).unwrap().contains("function c2("));
    assert!(std::fs::read_to_string(dir.join("elephc.out")).unwrap().contains("no way"));
    assert!(with.summary.lines().any(|l| l.starts_with("NEW refused ") && l.contains("case=2")), "{}", with.summary);
    let without = go(&fake, "without", &[]);
    assert_eq!(without.code, 0, "{}", without.summary);
    assert!(without.saved_dirs().is_empty(), "{:?}", without.saved_dirs());
    assert!(!without.summary.contains("baseline:"), "{}", without.summary);
}

/// Entries no case produced are listed as gone and never fail the run.
#[test]
fn gone_entries_are_listed_and_do_not_fail() {
    let fake = Fake::new("b-gone");
    let b = baseline_of_1_and_3(&fake);
    fake.install(&Spec::default());
    let r = go(&fake, "gone", &["--baseline", &b]);
    assert_eq!(r.code, 0, "{}", r.summary);
    assert!(r.summary.contains("baseline: 0 new, 0 known, 2 gone"), "{}", r.summary);
    assert_eq!(r.summary.lines().filter(|l| l.starts_with("GONE mismatch ") && l.contains("seed=1")).count(), 2, "{}", r.summary);
}

/// `--write-baseline` is sorted, identical across two runs, and read back by `--baseline` it gives exit 0.
#[test]
fn write_baseline_round_trips_and_is_deterministic() {
    let fake = Fake::new("b-round");
    fake.install(&mismatch_of(&[0, 1, 2, 3]));
    let (a, b) = (path(&fake, "a.txt"), path(&fake, "b.txt"));
    assert_eq!(go(&fake, "w1", &["--write-baseline", &a]).code, 1);
    assert_eq!(go(&fake, "w2", &["--write-baseline", &b]).code, 1);
    let text = std::fs::read_to_string(&a).unwrap();
    assert_eq!(text, std::fs::read_to_string(&b).unwrap());
    assert!(text.starts_with("# difffuzz baseline"), "{text}");
    let lines = entries(&a);
    assert_eq!(lines.len(), 4);
    let mut sorted = lines.clone();
    sorted.sort();
    assert_eq!(lines, sorted);
    let back = go(&fake, "back", &["--baseline", &a, "--write-baseline", &path(&fake, "c.txt")]);
    assert_eq!(back.code, 0, "{}", back.summary);
    assert!(back.summary.contains("baseline: 0 new, 4 known, 0 gone"), "{}", back.summary);
    assert_eq!(text, std::fs::read_to_string(path(&fake, "c.txt")).unwrap(), "known entries are written back too");
}

/// A missing baseline file and a malformed one exit 2 naming the file (and the line); an empty file is valid.
#[test]
fn baseline_file_errors_exit_2_and_an_empty_file_is_valid() {
    let fake = Fake::new("b-file");
    let missing = path(&fake, "nope.txt");
    assert_eq!(go(&fake, "m", &["--baseline", &missing]).code, 2);
    let bad = path(&fake, "bad.txt");
    std::fs::write(&bad, "# ok\n\nmismatch\n").unwrap();
    assert_eq!(go(&fake, "bad", &["--baseline", &bad]).code, 2);
    let unknown = path(&fake, "unknown.txt");
    std::fs::write(&unknown, "bogus 0123456789abcdef\n").unwrap();
    assert_eq!(go(&fake, "unk", &["--baseline", &unknown]).code, 2);
    let empty = path(&fake, "empty.txt");
    std::fs::write(&empty, "").unwrap();
    let r = go(&fake, "empty", &["--baseline", &empty]);
    assert_eq!(r.code, 0, "{}", r.summary);
    assert!(r.summary.contains("baseline: 0 new, 0 known, 0 gone"), "{}", r.summary);
}

/// An empty baseline file in the fake's directory.
fn empty_baseline(fake: &Fake) -> String {
    let empty = path(fake, "empty.txt");
    std::fs::write(&empty, "").unwrap();
    empty
}

/// `--print-new 2` with three new findings prints two dumps of the four labelled files and says one was not printed.
#[test]
fn print_new_prints_at_most_n_dumps_and_counts_the_rest() {
    let fake = Fake::new("b-print2");
    fake.install(&mismatch_of(&[1, 2, 3]));
    let empty = empty_baseline(&fake);
    let r = go(&fake, "p2", &["--baseline", &empty, "--print-new", "2"]);
    assert_eq!(r.code, 1, "{}", r.summary);
    assert_eq!(r.summary.matches("=== difffuzz new finding: mismatch ").count(), 2, "{}", r.summary);
    for label in ["--- case.php ---", "--- php.out ---", "--- elephc.out ---", "--- note.txt ---"] {
        assert_eq!(r.summary.matches(label).count(), 2, "{label}: {}", r.summary);
    }
    assert!(r.summary.contains("1 more new entries not printed (--print-new 2)"), "{}", r.summary);
    assert!(r.summary.contains("seed=1 case=1 gen=values") && r.summary.contains("case: 1"), "{}", r.summary);
    assert!(r.summary.contains("MUT"), "elephc.out of the dump holds the mutated line: {}", r.summary);
    assert!(!r.summary.contains("::group::"), "no GitHub syntax by default: {}", r.summary);
}

/// `--print-new 0` (the default) prints no dump; `--github-log` wraps each dump in a log group.
#[test]
fn print_new_zero_prints_none_and_github_log_groups_dumps() {
    let fake = Fake::new("b-print0");
    fake.install(&mismatch_of(&[1]));
    let empty = empty_baseline(&fake);
    let none = go(&fake, "p0", &["--baseline", &empty, "--print-new", "0"]);
    assert!(!none.summary.contains("--- case.php ---") && !none.summary.contains("more new entries"), "{}", none.summary);
    let grouped = go(&fake, "pg", &["--baseline", &empty, "--print-new", "1", "--github-log"]);
    assert!(grouped.summary.contains("::group::difffuzz new finding: mismatch "), "{}", grouped.summary);
    assert_eq!(grouped.summary.matches("::endgroup::").count(), 1, "{}", grouped.summary);
}

/// A saved file over the cap is cut and a line says how much.
#[test]
fn print_new_cuts_a_long_file() {
    let fake = Fake::new("b-cut");
    fake.install(&Spec { bin_post: "seq 1 5000".into(), ..Spec::default() });
    let empty = empty_baseline(&fake);
    let r = go(&fake, "cut", &["--baseline", &empty, "--print-new", "1"]);
    assert_eq!(r.code, 1, "{}", r.summary);
    assert!(r.summary.contains("[cut: showing "), "{}", r.summary);
    assert!(!r.summary.contains("\n4999\n"), "the tail of the long file is not printed: {}", r.summary);
}

/// A new refused entry prints its program and the compiler's diagnostic.
#[test]
fn print_new_prints_a_refused_program_and_diagnostic() {
    let fake = Fake::new("b-print-refused");
    fake.install(&Spec { build: "if grep -q 'function c2(' \"$f\"; then echo 'error: no way' >&2; exit 1; fi".into(), ..Spec::default() });
    let empty = empty_baseline(&fake);
    let r = go(&fake, "pr", &["--baseline", &empty, "--print-new", "3"]);
    assert_eq!(r.code, 1, "{}", r.summary);
    assert!(r.summary.contains("=== difffuzz new finding: refused "), "{}", r.summary);
    assert!(r.summary.contains("--- elephc.out (the compiler's diagnostic) ---") && r.summary.contains("no way"), "{}", r.summary);
    assert!(r.summary.contains("function c2("), "{}", r.summary);
}

/// `--print-baseline` prints the block when something is new; the block, saved as a file, is accepted by
/// `--baseline` and a rerun that reads it exits 0.
#[test]
fn print_baseline_block_round_trips_through_baseline() {
    let fake = Fake::new("b-print-bl");
    fake.install(&mismatch_of(&[1, 3]));
    let empty = empty_baseline(&fake);
    let written = path(&fake, "proposed.txt");
    let r = go(&fake, "pb", &["--baseline", &empty, "--write-baseline", &written, "--print-baseline", "--github-log"]);
    assert_eq!(r.code, 1, "{}", r.summary);
    assert!(r.summary.contains("::group::difffuzz proposed baseline\n----- BEGIN difffuzz baseline -----\n"), "{}", r.summary);
    let block = crate::logdump::extract_block(&r.summary).expect("block in the output");
    assert_eq!(block, std::fs::read_to_string(&written).unwrap());
    assert_eq!(block.lines().filter(|l| !l.starts_with('#')).count(), 2);
    let copied = path(&fake, "copied.txt");
    std::fs::write(&copied, &block).unwrap();
    let back = go(&fake, "pb-back", &["--baseline", &copied, "--print-baseline", "--write-baseline", &path(&fake, "again.txt")]);
    assert_eq!(back.code, 0, "{}", back.summary);
    assert!(back.summary.contains("baseline: 0 new, 2 known, 0 gone"), "{}", back.summary);
    assert!(!back.summary.contains("BEGIN difffuzz baseline"), "nothing is new: {}", back.summary);
}

/// The block is not printed when `--print-baseline` is absent.
#[test]
fn baseline_block_needs_print_baseline() {
    let fake = Fake::new("b-no-print-bl");
    fake.install(&mismatch_of(&[1]));
    let empty = empty_baseline(&fake);
    let r = go(&fake, "npb", &["--baseline", &empty, "--write-baseline", &path(&fake, "w.txt")]);
    assert_eq!(r.code, 1, "{}", r.summary);
    assert!(!r.summary.contains("BEGIN difffuzz baseline"), "{}", r.summary);
}
