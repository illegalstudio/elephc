//! Purpose:
//! Runs cases under php and elephc and classifies one case evaluated alone: scratch directories, program
//! writing, php validity, output formatting for findings and the comparison of the two implementations.
//!
//! Called from:
//! - `engine.rs`, `findings.rs` and `prescreen.rs`.
//!
//! Key details:
//! - php is the oracle: a case whose php run warns, errors or is incomplete is PHP-INVALID (a generator bug).
//! - Every program runs once per entry of `VARIANTS` so opaque `$n` branches take both directions.

use crate::engine::{Class, Config, PhpCase, PhpLines, Shared};
use crate::gen::Case;
use crate::program::{parse_output, render};
use crate::runner::{compile, run_binary, run_php, CompileError, Exec};
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;

/// Script arguments of the two runs of every program (`$argc` is 1 and 3).
pub const VARIANTS: [&[&str]; 2] = [&[], &["x", "y"]];

/// Result of evaluating one case alone.
#[derive(Clone, Debug)]
pub struct Solo {
    /// Classification.
    pub class: Class,
    /// php output text (all variants).
    pub php_out: String,
    /// elephc output text (all variants).
    pub el_out: String,
}

/// The outputs of the run that showed a suspected difference, saved with the finding when no solo run exists.
#[derive(Clone, Debug, Default)]
pub struct Evidence {
    /// php output text.
    pub php_out: String,
    /// elephc output text (the compiler's output for a compiler crash or hang).
    pub el_out: String,
}

/// What php and the binary printed for `case` in the batch run that showed a difference.
pub fn batch_evidence(case: &Case, php: &PhpCase, el: &[Exec]) -> Evidence {
    let text = |execs: &[Exec]| -> String { execs.iter().zip(VARIANTS).map(|(e, a)| show(&a.join(" "), e, Some(case.index))).collect() };
    Evidence { php_out: text(&php.execs), el_out: text(el) }
}

/// Maps a compile failure to its class and the compiler output to save with it.
/// A compiler that cannot be started ends the run.
pub fn class_of(sh: &Shared, e: CompileError) -> (Class, String) {
    match e {
        CompileError::Refused(m) => (Class::Refused(m), String::new()),
        CompileError::Spawn(m) => {
            sh.fail(m.clone());
            (Class::Refused(m), String::new())
        }
        CompileError::Crash { summary, output } => (Class::CompilerCrash(summary), output),
        CompileError::Timeout { summary, output } => (Class::CompilerTimeout(summary), output),
    }
}

/// Returns a fresh scratch directory.
pub fn fresh_dir(cfg: &Config, sh: &Shared) -> PathBuf {
    let n = sh.dirs.fetch_add(1, Ordering::SeqCst);
    let d = cfg.out.join("work").join(format!("{}-{n}", std::process::id()));
    if let Err(e) = std::fs::create_dir_all(&d) {
        sh.fail(format!("cannot create the scratch directory {}: {e}", d.display()));
    }
    d
}

/// Removes every scratch directory this process created under `out/work`, then `out/work` itself when empty:
/// the normal end of a run and its error paths (a run killed by a signal leaves them behind).
pub fn remove_scratch(cfg: &Config, sh: &Shared) {
    let work = cfg.out.join("work");
    for n in 0..sh.dirs.load(Ordering::SeqCst) {
        let _ = std::fs::remove_dir_all(work.join(format!("{}-{n}", std::process::id())));
    }
    let _ = std::fs::remove_dir(&work);
}

/// True when a php run is clean (exit 0, no stderr, no timeout).
pub fn php_clean(e: &Exec) -> bool {
    e.code == Some(0) && e.stderr.is_empty() && !e.timed_out
}

/// True when a php run of the given cases is usable as the oracle: clean, one line per case and nothing
/// printed outside the `case N:` framing (anything else is a generator bug).
pub fn php_valid(e: &Exec, cases: &[u64]) -> bool {
    let p = parse_output(&e.stdout);
    php_clean(e) && !p.has_anomaly() && cases.iter().all(|c| p.lines.contains_key(c))
}

/// Renders `cases` into `dir/prog.php`. A write error ends the run (`Shared::fail`) and returns `None`.
pub fn write_prog(sh: &Shared, dir: &Path, cases: &[Case]) -> Option<PathBuf> {
    let f = dir.join("prog.php");
    match std::fs::write(&f, render(cases)) {
        Ok(()) => Some(f),
        Err(e) => {
            sh.fail(format!("cannot write {}: {e}", f.display()));
            None
        }
    }
}

/// Largest piece of a captured output copied into a finding's output file.
const SHOWN_MAX: usize = 64 * 1024;

/// Text of a captured output, cut to `SHOWN_MAX` bytes with a note when it is longer.
fn clip(b: &[u8]) -> String {
    if b.len() <= SHOWN_MAX {
        return String::from_utf8_lossy(b).to_string();
    }
    format!("{}\n... ({} more bytes not shown)", String::from_utf8_lossy(&b[..SHOWN_MAX]), b.len() - SHOWN_MAX)
}

/// Formats one run for a finding's output file.
pub fn show(label: &str, e: &Exec, only_case: Option<u64>) -> String {
    let mut s = format!("== args={label} exit={:?} signal={:?} timeout={}\n", e.code, e.signal, e.timed_out);
    match only_case {
        Some(i) => {
            let p = parse_output(&e.stdout);
            match p.lines.get(&i) {
                Some(l) => s.push_str(&clip(l)),
                None => s.push_str("(no complete line for this case)"),
            }
            s.push('\n');
            if !p.lines.contains_key(&i) {
                s.push_str(&clip(&e.stdout));
                s.push('\n');
            }
            if !p.leading.is_empty() {
                s.push_str(&format!("-- printed before the first case line:\n{}", clip(&p.leading)));
            }
            if p.repeated.contains(&i) {
                s.push_str("-- the case line is printed more than once\n");
            }
            if !p.tail.is_empty() && p.lines.contains_key(&i) {
                s.push_str(&format!("-- printed after the last newline:\n{}\n", clip(&p.tail)));
            }
        }
        None => s.push_str(&clip(&e.stdout)),
    }
    if e.flooded {
        s.push_str(&format!("-- output passed the {} byte cap: the process group was killed and the output above is truncated\n", crate::runner::OUTPUT_CAP));
    }
    if !e.stderr.is_empty() {
        s.push_str("-- stderr:\n");
        s.push_str(&clip(&e.stderr));
    }
    s
}

/// Runs a set of cases under php once per variant and returns the executions.
pub fn php_runs(cfg: &Config, prog: &Path, dir: &Path) -> Vec<Exec> {
    VARIANTS.iter().map(|a| run_php(&cfg.tools, prog, a, dir)).collect()
}

/// Classifies the elephc executions of a case run alone against the (valid) php runs of the same program:
/// the complete stdout must be equal byte for byte, so nothing printed outside the case line goes unnoticed.
pub fn judge(case: &Case, php_execs: &[Exec], el: &[Exec]) -> Class {
    if el.iter().any(|e| e.timed_out) {
        return Class::Timeout;
    }
    if el.iter().any(|e| e.signal.is_some()) || el.iter().any(|e| !parse_output(&e.stdout).lines.contains_key(&case.index)) {
        return Class::Crash;
    }
    if el.iter().zip(php_execs).any(|(e, p)| e.stdout != p.stdout) {
        return Class::Mismatch;
    }
    if el.iter().zip(php_execs).any(|(e, p)| e.code != p.code) {
        return Class::Crash;
    }
    if el.iter().any(|e| !e.stderr.is_empty()) {
        return Class::Stderr;
    }
    Class::Identical
}

/// Verdicts of one group of valid cases compared with php.
pub struct GroupVerdict {
    /// One class per case before the first dead case.
    pub classes: Vec<Class>,
    /// Position of the first case without a complete line in some variant.
    pub dead: Option<usize>,
    /// True when the binary wrote to stderr in some variant (stderr cannot be attributed to a case).
    pub stderr: bool,
}

/// Compares the elephc runs of a group of valid cases with php: one class per case before the first dead
/// case, and the position of that dead case (the first without a complete line in some variant).
/// Output outside the framing is attributed to a case: leading output to the first, a repeated line to its
/// case, an unterminated tail to the last. The exit status and a hang after complete output belong to the last.
/// Stderr cannot be attributed: for a group of one case it makes the case STDERR when nothing else differs, for
/// a larger group it is only reported and the caller narrows the group down.
pub fn compare_group(group: &[Case], php: &PhpLines, el: &[Exec]) -> GroupVerdict {
    let parsed: Vec<_> = el.iter().map(|e| parse_output(&e.stdout)).collect();
    let dead = group.iter().position(|c| parsed.iter().any(|m| !m.lines.contains_key(&c.index)));
    let upto = dead.unwrap_or(group.len());
    let last_php = &php[&group[group.len() - 1].index].execs;
    let stderr = el.iter().any(|e| !e.stderr.is_empty());
    let exit_ok = el.iter().zip(last_php.iter()).all(|(e, p)| e.code == p.code && e.signal.is_none() && !e.timed_out);
    let mut classes = Vec::new();
    for (k, c) in group[..upto].iter().enumerate() {
        let expected = &php[&c.index].lines;
        let mut class = Class::Identical;
        for (v, m) in parsed.iter().enumerate() {
            let flagged = (k == 0 && !m.leading.is_empty()) || m.repeated.contains(&c.index) || (dead.is_none() && k + 1 == group.len() && !m.tail.is_empty());
            if m.lines[&c.index] != expected[v] || flagged {
                class = Class::Mismatch;
            }
        }
        // What follows the last case line (exit status, a hang after complete output) belongs to the last case.
        let is_last = dead.is_none() && k + 1 == group.len();
        if is_last && el.iter().any(|e| e.timed_out) {
            class = Class::Timeout;
        } else if is_last && class == Class::Identical && !exit_ok {
            class = Class::Crash;
        }
        if group.len() == 1 && class == Class::Identical && dead.is_none() && stderr {
            class = Class::Stderr;
        }
        classes.push(class);
    }
    GroupVerdict { classes, dead, stderr }
}

/// Evaluates one case alone: php validity, compilation, execution and comparison.
pub fn solo_eval(cfg: &Config, sh: &Shared, case: &Case) -> Solo {
    let dir = fresh_dir(cfg, sh);
    let Some(prog) = write_prog(sh, &dir, std::slice::from_ref(case)) else {
        // The run is ending on an I/O error; this placeholder is never saved (callers check `Shared::failed`).
        let _ = std::fs::remove_dir_all(&dir);
        return Solo { class: Class::Refused("run aborted".to_string()), php_out: String::new(), el_out: String::new() };
    };
    let pe = php_runs(cfg, &prog, &dir);
    let invalid = pe.iter().position(|e| !php_valid(e, &[case.index]));
    let php_out: String = pe.iter().zip(VARIANTS).map(|(e, a)| show(&a.join(" "), e, Some(case.index))).collect();
    let result = if let Some(v) = invalid {
        let msg = first_line(&pe[v].stderr).unwrap_or_else(|| "incomplete output".to_string());
        Solo { class: Class::PhpInvalid(msg), php_out, el_out: String::new() }
    } else {
        match compile(&cfg.tools, &prog, &dir) {
            Err(e) => {
                let (class, el_out) = class_of(sh, e);
                Solo { class, php_out, el_out }
            }
            Ok(bin) => {
                let el: Vec<Exec> = VARIANTS.iter().map(|a| run_binary(&cfg.tools, &bin, a, &dir)).collect();
                let class = judge(case, &pe, &el);
                let el_out: String = el.iter().zip(VARIANTS).map(|(e, a)| show(&a.join(" "), e, Some(case.index))).collect();
                Solo { class, php_out, el_out }
            }
        }
    };
    let _ = std::fs::remove_dir_all(&dir);
    result
}

/// First non-empty line of a byte buffer, trimmed to 160 characters.
pub fn first_line(b: &[u8]) -> Option<String> {
    String::from_utf8_lossy(b).lines().map(|l| l.trim().to_string()).find(|l| !l.is_empty()).map(|l| l.chars().take(160).collect())
}
