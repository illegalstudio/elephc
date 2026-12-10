//! Purpose:
//! Tests of the command line as a whole: `run` is called in-process against fake `php` and `elephc` scripts and
//! its exit status is checked.
//!
//! Called from:
//! - `main.rs` under `cfg(test)`.
//!
//! Key details:
//! - Real php is required (see `testkit::require_php`); the compiler is always a fake.

use crate::run;
use crate::testkit::{Fake, Spec};

/// Runs the command line with the fake tools and a small run (`extra` arguments are appended).
fn run_with(fake: &Fake, extra: &[&str]) -> i32 {
    let mut args: Vec<String> = ["--seed", "1", "--cases", "2", "--batch", "2", "--gen", "values", "--jobs", "1"].iter().map(|s| s.to_string()).collect();
    args.extend(["--elephc", &fake.dir.join("elephc").display().to_string(), "--php", &fake.dir.join("php").display().to_string()].map(String::from));
    args.extend(["--out", &fake.dir.join("out").display().to_string()].map(String::from));
    args.extend(extra.iter().map(|s| s.to_string()));
    run(&args)
}

/// A completed run with verdicts and nothing saved exits 0.
#[test]
fn clean_run_exits_0() {
    assert_eq!(run_with(&Fake::new("a1-clean"), &[]), 0);
}

/// A saved finding exits 1.
#[test]
fn run_with_a_finding_exits_1() {
    let fake = Fake::new("a1-finding");
    fake.install(&Spec { bin_post: "printf trailing".into(), ..Spec::default() });
    assert_eq!(run_with(&fake, &["--keep-going"]), 1);
}

/// A run where every case is refused judged nothing: exit 3.
#[test]
fn run_where_everything_is_refused_exits_3() {
    let fake = Fake::new("a1-refused");
    fake.install(&Spec { build: "echo 'error: nope' >&2; exit 1".into(), ..Spec::default() });
    assert_eq!(run_with(&fake, &[]), 3);
}

/// A compiler or php that cannot be started exits 3, whichever it is.
#[test]
fn unstartable_tools_exit_3() {
    let fake = Fake::new("a1-tools");
    assert_eq!(run_with(&fake, &["--elephc", "/nonexistent/elephc"]), 3);
    assert_eq!(run_with(&fake, &["--php", "/nonexistent/php"]), 3);
}

/// Usage errors exit 2: an unknown flag, a bad value, a zero job count, an `--emit` with a range, an overflow.
#[test]
fn usage_errors_exit_2() {
    let run_line = |line: &str| run(&line.split_whitespace().map(String::from).collect::<Vec<_>>());
    assert_eq!(run_line("--bogus"), 2);
    assert_eq!(run_line("--seed abc"), 2);
    assert_eq!(run_line("--jobs 0"), 2);
    assert_eq!(run_line("--batch 0"), 2);
    assert_eq!(run_line("--emit --case 1 --cases 4"), 2);
    assert_eq!(run_line("--start 18446744073709551615 --cases 5"), 2);
    assert_eq!(run_line("--gen nope"), 2);
}

/// An output directory that cannot be created exits 3.
#[test]
fn unusable_output_directory_exits_3() {
    let fake = Fake::new("a1-out");
    let blocker = fake.dir.join("blocker");
    std::fs::write(&blocker, "a file").unwrap();
    assert_eq!(run_with(&fake, &["--out", &blocker.join("out").display().to_string()]), 3);
}

/// `--emit` exits 0 and `--php-check` exits 0, 1 or 3 by what php says.
#[test]
fn emit_and_php_check_exit_statuses() {
    let fake = Fake::new("a1-modes");
    assert_eq!(run(&["--case", "3", "--emit"].map(String::from)), 0);
    assert_eq!(run_with(&fake, &["--php-check"]), 0);
    assert_eq!(run_with(&fake, &["--php-check", "--php", "/nonexistent/php"]), 3);
    fake.install(&Spec { php_hook: "echo boom >&2".into(), ..Spec::default() });
    assert_eq!(run_with(&fake, &["--php-check"]), 1);
}
