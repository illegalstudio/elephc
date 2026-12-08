//! Purpose:
//! Tests of the verdict logic: the engine is run against fake `php` and `elephc` scripts and the statistics and
//! saved findings are checked.
//!
//! Called from:
//! - `main.rs` under `cfg(test)`.
//!
//! Key details:
//! - Real php is required (see `testkit::require_php`); the compiler is always a fake.

use crate::engine::process_batch;
use crate::testkit::{case, saved, shared, totals, Fake, Spec};
use std::time::Duration;

/// A php-invalid case inside a batch must not turn a clean last case into a crash: the binary's exit status is
/// compared with the php run of its own case, not with the failed batch run (which exited 3).
#[test]
fn invalid_case_in_batch_does_not_crash_the_last_case() {
    let fake = Fake::new("a3");
    let cfg = fake.config();
    let sh = shared();
    process_batch(&cfg, &sh, vec![case(0, &["d($n);"]), case(1, &["exit(3);"]), case(2, &["d($n + 1);"])]);
    let t = totals(&sh);
    assert_eq!((t.identical, t.php_invalid, t.crash, t.mismatch, t.batch_only), (2, 1, 0, 0, 0));
}

/// A binary that prints every case line and then hangs is a TIMEOUT, not a CRASH.
#[test]
fn timeout_after_complete_output_is_a_timeout() {
    let fake = Fake::new("a6");
    fake.install(&Spec { bin_post: "sleep 5".into(), ..Spec::default() });
    let mut cfg = fake.config();
    cfg.tools.timeout = Duration::from_secs(1);
    let sh = shared();
    process_batch(&cfg, &sh, vec![case(0, &["d($n);"]), case(1, &["d($n + 1);"]), case(2, &["d($n + 2);"])]);
    let t = totals(&sh);
    assert_eq!((t.identical, t.timeout, t.crash), (2, 1, 0));
}

/// Runs three cases against a binary whose output is shaped by `spec` and returns (identical, mismatch).
fn three_cases_with(tag: &str, spec: Spec) -> (usize, usize) {
    let fake = Fake::new(tag);
    fake.install(&spec);
    let sh = shared();
    process_batch(&fake.config(), &sh, vec![case(0, &["d($n);"]), case(1, &["d($n + 1);"]), case(2, &["d($n + 2);"])]);
    let t = totals(&sh);
    (t.identical, t.mismatch)
}

/// An unterminated segment after the last case line is a difference, not dropped output.
#[test]
fn trailing_output_without_newline_is_a_mismatch() {
    assert_eq!(three_cases_with("a4-tail", Spec { bin_post: "printf trailing-no-newline".into(), ..Spec::default() }), (2, 1));
}

/// Lines printed before the first case line are a difference.
#[test]
fn leading_output_is_a_mismatch() {
    assert_eq!(three_cases_with("a4-lead", Spec { bin_pre: "echo 'Warning: leading garbage'".into(), ..Spec::default() }), (2, 1));
}

/// A case line printed twice (the same text again) is a difference attributed to that case.
#[test]
fn repeated_case_line_is_a_mismatch() {
    let again = "php -n \"$0.php\" \"$@\" | grep '^case 1:'";
    assert_eq!(three_cases_with("a4-dup", Spec { bin_post: again.into(), ..Spec::default() }), (2, 1));
}

/// Stderr output with equal stdout and exit status is its own class; the group is narrowed down so only the
/// case that wrote it is reported (the binary writes to stderr only when case 1 is in the program).
#[test]
fn stderr_output_is_attributed_to_its_case() {
    let fake = Fake::new("a5");
    fake.install(&Spec { bin_post: "grep -q 'function c1(' \"$0.php\" && echo 'Warning: boom' >&2".into(), ..Spec::default() });
    let sh = shared();
    process_batch(&fake.config(), &sh, vec![case(0, &["d($n);"]), case(1, &["d($n + 1);"]), case(2, &["d($n + 2);"])]);
    let t = totals(&sh);
    assert_eq!((t.identical, t.stderr, t.crash, t.mismatch), (2, 1, 0, 0));
}

/// A stdout difference stays a MISMATCH even when the binary also wrote to stderr.
#[test]
fn stderr_does_not_hide_a_stdout_difference() {
    let spec = Spec { bin_post: "printf trailing; echo 'Warning: boom' >&2".into(), ..Spec::default() };
    let fake = Fake::new("a5-mix");
    fake.install(&spec);
    let sh = shared();
    process_batch(&fake.config(), &sh, vec![case(0, &["d($n);"])]);
    let t = totals(&sh);
    assert_eq!((t.mismatch, t.stderr), (1, 0));
}

/// A case run alone that writes to stderr is saved as STDERR.
#[test]
fn solo_stderr_is_saved() {
    let fake = Fake::new("a5-solo");
    fake.install(&Spec { bin_post: "echo 'Warning: boom' >&2".into(), ..Spec::default() });
    let mut cfg = fake.config();
    cfg.min_budget = 4;
    let sh = shared();
    process_batch(&cfg, &sh, vec![case(0, &["d($n);"])]);
    assert_eq!(totals(&sh).stderr, 1);
    assert!(sh.stats().saved.iter().any(|s| s.contains("[STDERR]")));
}

/// Runs three cases against a compiler that misbehaves on the program holding case 1 and returns the totals and
/// the saved findings. `spec` shapes the fake compiler, `compile_timeout` is its timeout in seconds.
fn compiler_fault(tag: &str, spec: Spec, compile_timeout: u64) -> (crate::engine::Counts, Vec<(std::path::PathBuf, String)>, Fake) {
    let fake = Fake::new(tag);
    fake.install(&spec);
    let mut cfg = fake.config();
    cfg.min_budget = 4;
    cfg.tools.compile_timeout = Duration::from_secs(compile_timeout);
    let sh = shared();
    process_batch(&cfg, &sh, vec![case(0, &["d($n);"]), case(1, &["d($n + 1);"]), case(2, &["d($n + 2);"])]);
    (totals(&sh), saved(&sh), fake)
}

/// Shell condition true for the program that contains case 1.
const HAS_C1: &str = "grep -q 'function c1(' \"$f\"";

/// A compiler panic is COMPILER-CRASH and is saved with the compiler's output, not counted as refused.
#[test]
fn compiler_panic_is_a_finding() {
    let build = format!("if {HAS_C1}; then echo \"thread 'main' panicked at src/x.rs:1:1:\" >&2; echo boom >&2; exit 101; fi");
    let (t, saved, _fake) = compiler_fault("a2-panic", Spec { build, ..Spec::default() }, 20);
    assert_eq!((t.identical, t.compiler_crash, t.refused), (2, 1, 0));
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].1, "COMPILER-CRASH");
    let out = std::fs::read_to_string(saved[0].0.join("elephc.out")).unwrap();
    assert!(out.contains("panicked at"), "compiler output is saved: {out}");
}

/// A compiler killed by a signal is COMPILER-CRASH.
#[test]
fn compiler_signal_is_a_finding() {
    let build = format!("if {HAS_C1}; then kill -SEGV $$; fi");
    let (t, saved, _fake) = compiler_fault("a2-signal", Spec { build, ..Spec::default() }, 20);
    assert_eq!((t.identical, t.compiler_crash, t.refused), (2, 1, 0));
    assert_eq!(saved[0].1, "COMPILER-CRASH");
}

/// A compiler that hangs is COMPILER-TIMEOUT.
#[test]
fn compiler_hang_is_a_finding() {
    let build = format!("if {HAS_C1}; then sleep 5; fi");
    let (t, saved, _fake) = compiler_fault("a2-hang", Spec { build, ..Spec::default() }, 1);
    assert_eq!((t.identical, t.compiler_timeout, t.refused), (2, 1, 0));
    assert_eq!(saved[0].1, "COMPILER-TIMEOUT");
}

/// A crash of `elephc build --check` (the prescreen) is a finding as well.
#[test]
fn check_panic_is_a_finding() {
    let fault = "echo \"thread 'main' panicked at src/x.rs:1:1:\" >&2; exit 101";
    let check = format!("if grep -q 'function c1(' \"$2\"; then {fault}; fi; exit 0");
    let build = format!("if {HAS_C1}; then {fault}; fi");
    let (t, saved, _fake) = compiler_fault("a2-check", Spec { check, build, ..Spec::default() }, 20);
    assert_eq!((t.identical, t.compiler_crash, t.refused), (2, 1, 0));
    assert_eq!(saved[0].1, "COMPILER-CRASH");
}

/// An ordinary diagnostic stays REFUSED and is not saved.
#[test]
fn ordinary_diagnostic_stays_refused() {
    let build = format!("if {HAS_C1}; then echo 'error: Unsupported construct' >&2; exit 1; fi");
    let (t, saved, _fake) = compiler_fault("a2-refused", Spec { build, ..Spec::default() }, 20);
    assert_eq!((t.identical, t.refused, t.compiler_crash, t.compiler_timeout), (2, 1, 0, 0));
    assert!(saved.is_empty());
}

/// Statistics mode counts suspects in their own column, not as mismatches, and saves the batch run's outputs.
#[test]
fn unconfirmed_suspects_have_their_own_column_and_outputs() {
    let fake = Fake::new("a9-unconfirmed");
    fake.install(&Spec { bin_post: "printf trailing".into(), ..Spec::default() });
    let mut cfg = fake.config();
    cfg.min_budget = 0;
    let sh = shared();
    process_batch(&cfg, &sh, vec![case(0, &["d($n);"]), case(1, &["d($n + 1);"]), case(2, &["d($n + 2);"])]);
    let t = totals(&sh);
    assert_eq!((t.identical, t.unconfirmed, t.mismatch, t.crash), (2, 1, 0, 0));
    let saved = saved(&sh);
    assert_eq!(saved[0].1, "UNCONFIRMED-MISMATCH");
    let (php, el) = (std::fs::read_to_string(saved[0].0.join("php.out")).unwrap(), std::fs::read_to_string(saved[0].0.join("elephc.out")).unwrap());
    assert!(php.contains("case 2:") && el.contains("case 2:") && el.contains("trailing"), "php.out: {php}\nelephc.out: {el}");
    let note = std::fs::read_to_string(saved[0].0.join("note.txt")).unwrap();
    assert!(note.contains("case.php: the whole batch program") && note.contains("--emit"), "{note}");
}

/// Runs the three cases with a binary that prints trailing output, so the last case is a suspect, while the
/// fake tools misbehave when a program holds a single case function; returns the totals and the saved findings.
fn suspect_that_cannot_run_alone(tag: &str, spec: Spec) -> (crate::engine::Counts, Vec<(std::path::PathBuf, String)>, Fake) {
    let fake = Fake::new(tag);
    fake.install(&Spec { bin_post: "printf trailing".into(), ..spec });
    let sh = shared();
    process_batch(&fake.config(), &sh, vec![case(0, &["d($n);"]), case(1, &["d($n + 1);"]), case(2, &["d($n + 2);"])]);
    (totals(&sh), saved(&sh), fake)
}

/// Shell text true when the program in `$f` holds exactly one case function.
const SINGLE: &str = "[ \"$(grep -c '^function c' \"$f\")\" = 1 ]";

/// A suspect the compiler refuses when run alone is saved as BATCH-ONLY with the reason, not dropped.
#[test]
fn suspect_refused_alone_is_saved_as_batch_only() {
    let build = format!("if {SINGLE}; then echo 'error: refused alone' >&2; exit 1; fi");
    let (t, saved, _fake) = suspect_that_cannot_run_alone("a9-refused", Spec { build, ..Spec::default() });
    assert_eq!((t.identical, t.batch_only, t.refused, t.mismatch), (2, 1, 0, 0));
    assert_eq!(saved[0].1, "BATCH-ONLY");
    let note = std::fs::read_to_string(saved[0].0.join("note.txt")).unwrap();
    assert!(note.contains("alone the compiler refuses it: error: refused alone"), "{note}");
}

/// A suspect php rejects when run alone is saved as BATCH-ONLY with the reason, not dropped.
#[test]
fn suspect_invalid_alone_is_saved_as_batch_only() {
    let php_hook = format!("for a in \"$@\"; do case \"$a\" in *.php) f=\"$a\";; esac; done; if {SINGLE}; then echo boom >&2; fi");
    let (t, saved, _fake) = suspect_that_cannot_run_alone("a9-invalid", Spec { php_hook, ..Spec::default() });
    assert_eq!((t.identical, t.batch_only, t.php_invalid), (2, 1, 0));
    assert_eq!(saved[0].1, "BATCH-ONLY");
    let note = std::fs::read_to_string(saved[0].0.join("note.txt")).unwrap();
    assert!(note.contains("alone php rejects it") && note.contains("boom"), "{note}");
}

/// Two runs into the same output directory must not overwrite each other's findings.
#[test]
fn findings_of_two_runs_do_not_overwrite_each_other() {
    let fake = Fake::new("a7-collide");
    fake.install(&Spec { bin_post: "printf trailing".into(), ..Spec::default() });
    let cfg = fake.config();
    let (first, second) = (shared(), shared());
    process_batch(&cfg, &first, vec![case(0, &["d($n);"])]);
    process_batch(&cfg, &second, vec![case(0, &["d($n);"])]);
    let (a, b) = (saved(&first), saved(&second));
    assert_eq!((a.len(), b.len()), (1, 1));
    assert_ne!(a[0].0, b[0].0, "the second finding must get its own directory");
    assert!(a[0].0.join("case.php").exists() && b[0].0.join("case.php").exists());
    assert!(a[0].0.ends_with("mismatch-1-0"), "the name carries the class, seed and case: {:?}", a[0].0);
}

/// php-invalid files of two runs do not overwrite each other either, and are listed as findings.
#[test]
fn php_invalid_files_of_two_runs_do_not_overwrite_each_other() {
    let fake = Fake::new("a7-invalid");
    let cfg = fake.config();
    let (first, second) = (shared(), shared());
    for sh in [&first, &second] {
        process_batch(&cfg, sh, vec![case(0, &["d($n);"]), case(1, &["exit(3);"])]);
    }
    let (a, b) = (saved(&first), saved(&second));
    assert_eq!((a.len(), b.len()), (1, 1));
    assert_eq!((a[0].1.as_str(), b[0].1.as_str()), ("PHP-INVALID", "PHP-INVALID"));
    assert_ne!(a[0].0, b[0].0);
    assert!(a[0].0.exists() && b[0].0.exists());
}

/// A finding that cannot be written is reported as a failed save and not listed as saved.
#[test]
fn failed_save_is_reported_not_claimed() {
    let fake = Fake::new("a7-fail");
    fake.install(&Spec { bin_post: "printf trailing".into(), ..Spec::default() });
    let cfg = fake.config();
    // Every candidate name already exists, so the exclusive creation gives up.
    std::fs::create_dir_all(cfg.out.join("mismatch-1-0")).unwrap();
    for n in 2..=100 {
        std::fs::create_dir_all(cfg.out.join(format!("mismatch-1-0-{n}"))).unwrap();
    }
    let sh = shared();
    process_batch(&cfg, &sh, vec![case(0, &["d($n);"])]);
    assert!(saved(&sh).is_empty());
    assert_eq!(sh.stats().save_errors.len(), 1);
}

/// A reduction whose php output shows an error the original did not is rejected, whatever the error: removing the
/// declaration `c0_zz` that wins keeps the same class of difference but turns php's DivisionByZeroError into a
/// TypeError (not one of the four lookup errors the old guard knew).
#[test]
fn minimiser_rejects_a_reduction_that_adds_a_php_error() {
    let fake = Fake::new("a8");
    fake.install(&Spec { bin_post: "grep -q intdiv \"$0.php\" && printf trailing".into(), ..Spec::default() });
    let mut cfg = fake.config();
    cfg.min_budget = 30;
    let mut c = case(0, &["try { d(intdiv(1, c0_zz())); } catch (Throwable $e) { e($e); }"]);
    c.decls = vec!["function c0_zz() { return 0; }".into(), "if (!function_exists('c0_zz')) { function c0_zz() { return 'abc'; } }".into()];
    let sh = shared();
    process_batch(&cfg, &sh, vec![c]);
    let saved = saved(&sh);
    assert_eq!(saved.len(), 1, "{saved:?}");
    let program = std::fs::read_to_string(saved[0].0.join("case.php")).unwrap();
    assert!(program.contains("return 0;") && !program.contains("'abc'"), "the reduction must keep the original error:\n{program}");
}

/// A binary that prints without end is killed at the output cap and reported (crash-like), with a note in the saved
/// output that says the output was cut; the saved file stays small.
#[test]
fn runaway_output_is_killed_and_reported() {
    let fake = Fake::new("b2-flood");
    fake.install(&Spec { bin_all: "#!/bin/bash\nexec yes\n".into(), ..Spec::default() });
    let sh = shared();
    process_batch(&fake.config(), &sh, vec![case(0, &["d($n);"])]);
    assert_eq!(totals(&sh).crash, 1);
    let saved = saved(&sh);
    assert_eq!(saved[0].1, "CRASH");
    let el = std::fs::read_to_string(saved[0].0.join("elephc.out")).unwrap();
    assert!(el.contains("byte cap") && el.len() < 1 << 20, "elephc.out is {} bytes", el.len());
}

/// A thread that panicked while holding the statistics lock must not make the other threads panic: recording and
/// reading the statistics still work.
#[test]
fn poisoned_statistics_lock_does_not_cascade() {
    let sh = shared();
    let panicked = std::thread::scope(|s| {
        s.spawn(|| {
            let _guard = sh.stats.lock().unwrap();
            panic!("deliberate panic while holding the statistics lock");
        })
        .join()
        .is_err()
    });
    assert!(panicked && sh.stats.is_poisoned());
    crate::findings::record(&sh, "t", &crate::engine::Class::Identical, false);
    assert_eq!(totals(&sh).identical, 1);
}

/// A scratch area that cannot be created ends the run with a message and exit 3, the summary data is intact and no
/// worker panics (before, `expect` panicked the threads and the summary was lost).
#[test]
fn unwritable_scratch_area_ends_the_run_cleanly() {
    let fake = Fake::new("b4-scratch");
    let blocker = fake.dir.join("blocker");
    std::fs::write(&blocker, "a file where a directory is needed").unwrap();
    let mut cfg = fake.config();
    cfg.out = blocker.join("out");
    let batches = vec![vec![case(0, &["d($n);"])], vec![case(1, &["d($n);"])], vec![case(2, &["d($n);"])]];
    let sh = crate::engine::run_all(&cfg, batches, 2);
    assert!(sh.failed());
    assert!(sh.stats().fatal.as_deref().unwrap_or("").contains("scratch directory"), "{:?}", sh.stats().fatal);
    assert_eq!(crate::status::exit_status(&sh.stats()), 3);
}

/// A program file that cannot be written ends the run, and no scratch directory is left behind, on the error path
/// as on the normal one.
#[test]
fn scratch_directories_are_removed_on_every_path() {
    let fake = Fake::new("b6-scratch");
    let cfg = fake.config();
    let work = cfg.out.join("work");
    let first = work.join(format!("{}-0", std::process::id()));
    // The program file of the first scratch directory is a directory, so writing it fails.
    std::fs::create_dir_all(first.join("prog.php")).unwrap();
    let failed = crate::engine::run_all(&cfg, vec![vec![case(0, &["d($n);"])]], 1);
    assert!(failed.failed());
    assert!(!work.exists(), "the error path left {:?}", std::fs::read_dir(&work).map(|d| d.count()));
    let ok = crate::engine::run_all(&cfg, vec![vec![case(0, &["d($n);"])]], 1);
    assert!(!ok.failed() && totals(&ok).identical == 1);
    assert!(!work.exists(), "the normal path left the work directory");
}

/// A case run alone compares its complete stdout: extra output after the line makes it a confirmed MISMATCH.
#[test]
fn solo_confirmation_compares_the_whole_stdout() {
    let fake = Fake::new("a4-solo");
    fake.install(&Spec { bin_post: "printf trailing".into(), ..Spec::default() });
    let mut cfg = fake.config();
    cfg.min_budget = 4;
    let sh = shared();
    process_batch(&cfg, &sh, vec![case(0, &["d($n);"])]);
    let t = totals(&sh);
    assert_eq!((t.mismatch, t.batch_only, t.identical), (1, 0, 0));
    assert!(sh.stats().saved.iter().any(|s| s.contains("[MISMATCH]")));
}
