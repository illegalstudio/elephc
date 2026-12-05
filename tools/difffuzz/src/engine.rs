//! Purpose:
//! Orchestrates batches: validates cases under php, compiles with elephc (bisecting refusals), compares
//! per-case output lines and accumulates statistics. Classification, findings and the prescreen live in
//! `verdict.rs`, `findings.rs` and `prescreen.rs`.
//!
//! Called from:
//! - `main.rs`.
//!
//! Key details:
//! - A refused batch is split in halves until the refusing cases are isolated, so one unsupported construct
//!   does not hide the other cases of its batch.
//! - A batch that dies (signal, timeout, fatal) is attributed to the first case without a complete line;
//!   that case is re-run alone and the cases after it are re-run as a new batch.

use crate::baseline::{Baseline, Entry};
use crate::findings::{confirm, invalid_case, record, refuse_case};
use crate::gen::{generate_case, generator_for, Case};
use crate::prescreen::prescreen;
use crate::program::{parse_lines, render};
use crate::runner::{compile, run_binary, Exec, Tools};
use crate::verdict::{
    batch_evidence, class_of, compare_group, first_line, fresh_dir, php_runs, php_valid, remove_scratch, write_prog, Evidence, GroupVerdict, VARIANTS,
};
use std::collections::{BTreeMap, HashMap, VecDeque};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};

/// Run configuration.
#[derive(Clone, Debug)]
pub struct Config {
    /// Run seed.
    pub seed: u64,
    /// Enabled generator names.
    pub gens: Vec<String>,
    /// External tools and timeouts.
    pub tools: Tools,
    /// Output directory for findings and scratch space.
    pub out: PathBuf,
    /// Probe budget for minimisation.
    pub min_budget: usize,
    /// Keep going after the first finding.
    pub keep_going: bool,
    /// The `--gen` argument as typed (for reproduction commands).
    pub gen_arg: Option<String>,
    /// Known differences (`--baseline`); `None` when the run has no baseline.
    pub baseline: Option<Baseline>,
}

/// Outcome class of one case.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Class {
    /// Same output under both implementations.
    Identical,
    /// Different output.
    Mismatch,
    /// The compiled binary died on a signal, exited differently or hit a fatal error.
    Crash,
    /// The compiled binary exceeded the timeout.
    Timeout,
    /// The compiled binary wrote to stderr while its stdout and exit status equal php's.
    Stderr,
    /// The compiler panicked or died on a signal (one line naming it).
    CompilerCrash(String),
    /// The compiler exceeded the compile timeout (one line naming the stage).
    CompilerTimeout(String),
    /// elephc refused to compile (first diagnostic): an ordinary diagnostic, not a finding.
    Refused(String),
    /// php itself warned or failed: a generator bug.
    PhpInvalid(String),
}

impl Class {
    /// Upper-case name used in saved findings and in the summary.
    pub fn kind(&self) -> &'static str {
        match self {
            Class::Identical => "IDENTICAL",
            Class::Mismatch => "MISMATCH",
            Class::Crash => "CRASH",
            Class::Timeout => "TIMEOUT",
            Class::Stderr => "STDERR",
            Class::CompilerCrash(_) => "COMPILER-CRASH",
            Class::CompilerTimeout(_) => "COMPILER-TIMEOUT",
            Class::Refused(_) => "REFUSED",
            Class::PhpInvalid(_) => "PHP-INVALID",
        }
    }

    /// Lower-case class name used in a baseline (`mismatch`, `compiler-crash`, `refused`, `php-invalid`...).
    pub fn key_name(&self) -> String {
        self.kind().to_lowercase()
    }
}

/// Per-generator counters.
#[derive(Clone, Debug, Default)]
pub struct Counts {
    /// Identical cases.
    pub identical: usize,
    /// Mismatches confirmed alone.
    pub mismatch: usize,
    /// Differences that only appear in the batch.
    pub batch_only: usize,
    /// Crashes.
    pub crash: usize,
    /// Timeouts.
    pub timeout: usize,
    /// Cases whose binary wrote to stderr with stdout and exit status equal to php's.
    pub stderr: usize,
    /// Suspects counted in statistics mode (`--min-budget 0`), never confirmed alone.
    pub unconfirmed: usize,
    /// Compiler panics and signal deaths.
    pub compiler_crash: usize,
    /// Compiler timeouts.
    pub compiler_timeout: usize,
    /// Refusals.
    pub refused: usize,
    /// php-invalid cases.
    pub php_invalid: usize,
    /// Cases that ran after the prescreen removed refused statements from them.
    pub salvaged: usize,
    /// Statements removed by the prescreen because elephc refused them.
    pub refused_stmts: usize,
    /// Cases found in the baseline (`--baseline`): not saved, not confirmed.
    pub known: usize,
    /// Known cases of a class that reaches a verdict (everything but refused and php-invalid); they are in no class column.
    pub known_judged: usize,
}

/// Accumulated statistics of a run.
#[derive(Debug, Default)]
pub struct Stats {
    /// Counters per generator.
    pub by_gen: BTreeMap<String, Counts>,
    /// Refusal histogram.
    pub refusals: BTreeMap<String, usize>,
    /// php-invalid histogram (first stderr line).
    pub invalid: BTreeMap<String, usize>,
    /// Saved finding directories.
    pub saved: Vec<String>,
    /// Findings that could not be written (message of each); any entry makes the run exit 3.
    pub save_errors: Vec<String>,
    /// First I/O error that ended the run (scratch directory, program file, compiler start); makes it exit 3.
    pub fatal: Option<String>,
    /// Every case that differs from php (or is refused or php-invalid), by baseline key.
    pub entries: BTreeMap<String, Entry>,
    /// Directories saved for each case index (a baseline listing says where a new entry went).
    pub saved_for: BTreeMap<u64, Vec<String>>,
    /// True when the run has a baseline: the exit status then counts entries that are not in it.
    pub baseline_active: bool,
}

/// Shared state of a run.
pub struct Shared {
    /// Statistics under a lock; use `stats()`, which survives a poisoned lock.
    pub stats: Mutex<Stats>,
    /// Set to stop taking new batches.
    pub stop: AtomicBool,
    /// Unique scratch directory counter.
    pub dirs: AtomicU64,
}

impl Shared {
    /// Fresh state for a run.
    pub fn new() -> Shared {
        Shared { stats: Mutex::new(Stats::default()), stop: AtomicBool::new(false), dirs: AtomicU64::new(0) }
    }

    /// Locks the statistics. A thread that panicked while holding the lock must not make every other thread panic
    /// and lose the summary, so a poisoned lock is used as it is.
    pub fn stats(&self) -> MutexGuard<'_, Stats> {
        self.stats.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Ends the run on an I/O error: the first message is kept, reported on stderr, and no new batch is taken.
    pub fn fail(&self, msg: String) {
        let mut st = self.stats();
        if st.fatal.is_none() {
            eprintln!("difffuzz: {msg}");
            st.fatal = Some(msg);
        }
        self.stop.store(true, Ordering::SeqCst);
    }

    /// True once `fail` was called.
    pub fn failed(&self) -> bool {
        self.stats().fatal.is_some()
    }
}

/// What php printed and returned for one valid case, from the run that validated it.
#[derive(Clone, Debug)]
pub struct PhpCase {
    /// The case line of each variant.
    pub lines: Vec<Vec<u8>>,
    /// The php runs (one per variant) that produced the lines: the batch run, or the case's own run when
    /// the batch run failed because of another case.
    pub execs: Arc<Vec<Exec>>,
}

/// php results of every valid case.
pub type PhpLines = HashMap<u64, PhpCase>;

/// Processes one batch of cases end to end.
pub fn process_batch(cfg: &Config, sh: &Shared, cases: Vec<Case>) {
    let cases = prescreen(cfg, sh, cases);
    if cases.is_empty() {
        return;
    }
    let dir = fresh_dir(cfg, sh);
    let Some(prog) = write_prog(sh, &dir, &cases) else {
        return;
    };
    let pe = php_runs(cfg, &prog, &dir);
    let mut valid: Vec<Case> = Vec::new();
    let mut php_lines: PhpLines = HashMap::new();
    let indices: Vec<u64> = cases.iter().map(|c| c.index).collect();
    if pe.iter().all(|e| php_valid(e, &indices)) {
        let parsed: Vec<_> = pe.iter().map(|e| parse_lines(&e.stdout)).collect();
        let shared_execs = Arc::new(pe);
        for c in &cases {
            php_lines.insert(c.index, PhpCase { lines: parsed.iter().map(|m| m[&c.index].clone()).collect(), execs: shared_execs.clone() });
        }
        valid = cases.clone();
    } else {
        // Find the invalid cases by running each alone under php.
        let mut any_invalid = false;
        for c in &cases {
            let d = fresh_dir(cfg, sh);
            let Some(p) = write_prog(sh, &d, std::slice::from_ref(c)) else {
                return;
            };
            let r = php_runs(cfg, &p, &d);
            let m: Vec<_> = r.iter().map(|e| parse_lines(&e.stdout)).collect();
            if r.iter().all(|e| php_valid(e, &[c.index])) {
                php_lines.insert(c.index, PhpCase { lines: m.iter().map(|x| x[&c.index].clone()).collect(), execs: Arc::new(r) });
                valid.push(c.clone());
            } else {
                any_invalid = true;
                let msg = r.iter().find_map(|e| first_line(&e.stderr)).unwrap_or_else(|| "incomplete php output".to_string());
                invalid_case(cfg, sh, c, &msg, true);
            }
            let _ = std::fs::remove_dir_all(&d);
        }
        if !any_invalid {
            let msg = pe.iter().find_map(|e| first_line(&e.stderr)).unwrap_or_else(|| "batch-only php failure".to_string());
            for c in &cases {
                // Not saved without a baseline (as before); with one, a new entry must leave something to read.
                invalid_case(cfg, sh, c, &format!("batch-only: {msg}"), cfg.baseline.is_some());
            }
            valid.clear();
        }
    }
    let _ = std::fs::remove_dir_all(&dir);
    elephc_batches(cfg, sh, valid, &php_lines);
}

/// Compiles and compares groups of valid cases, splitting refused groups and re-running after a dead case.
/// The exit status of a binary is compared with the php runs of its last case, never with a failed batch run.
pub fn elephc_batches(cfg: &Config, sh: &Shared, cases: Vec<Case>, php: &PhpLines) {
    let mut stack: VecDeque<Vec<Case>> = VecDeque::new();
    stack.push_back(cases);
    while let Some(group) = stack.pop_front() {
        if group.is_empty() || sh.stop.load(Ordering::SeqCst) {
            continue;
        }
        let dir = fresh_dir(cfg, sh);
        let Some(prog_path) = write_prog(sh, &dir, &group) else {
            return;
        };
        let program = render(&group);
        match compile(&cfg.tools, &prog_path, &dir) {
            Err(e) => {
                let (class, output) = class_of(sh, e);
                if group.len() > 1 {
                    let mid = group.len() / 2;
                    stack.push_back(group[..mid].to_vec());
                    stack.push_back(group[mid..].to_vec());
                } else if let Class::Refused(msg) = &class {
                    eprintln!("  refused case {} ({}): {msg}", group[0].index, group[0].generator);
                    refuse_case(cfg, sh, &group[0], msg);
                } else {
                    // A compiler crash or hang on a single case is a finding, confirmed alone like the others.
                    confirm(cfg, sh, &group[0], &program, &class, Evidence { php_out: String::new(), el_out: output });
                }
            }
            Ok(bin) => {
                let el: Vec<Exec> = VARIANTS.iter().map(|a| run_binary(&cfg.tools, &bin, a, &dir)).collect();
                let GroupVerdict { classes, dead, stderr } = compare_group(&group, php, &el);
                // Stderr cannot be attributed to a case: the cases that look identical are run again in a
                // smaller group (halves when nothing else was found) until a single case carries it.
                let mut quiet: Vec<Case> = Vec::new();
                for (c, class) in group.iter().zip(classes) {
                    if class != Class::Identical {
                        confirm(cfg, sh, c, &program, &class, batch_evidence(c, &php[&c.index], &el));
                    } else if stderr && group.len() > 1 {
                        quiet.push(c.clone());
                    } else {
                        record(sh, &c.generator, &class, false);
                    }
                }
                if quiet.len() > 1 && quiet.len() == group.len() {
                    let mid = quiet.len() / 2;
                    stack.push_back(quiet[..mid].to_vec());
                    stack.push_back(quiet[mid..].to_vec());
                } else if !quiet.is_empty() {
                    stack.push_back(quiet);
                }
                if let Some(i) = dead {
                    let suspect = group[i].clone();
                    let kind = if el.iter().any(|e| e.timed_out) { Class::Timeout } else { Class::Crash };
                    confirm(cfg, sh, &suspect, &program, &kind, batch_evidence(&suspect, &php[&suspect.index], &el));
                    if i + 1 < group.len() {
                        stack.push_back(group[i + 1..].to_vec());
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Builds the batches `[start, start + cases)` of size `batch`.
pub fn build_batches(cfg: &Config, start: u64, cases: u64, batch: u64) -> Vec<Vec<Case>> {
    let mut out = Vec::new();
    let mut i = start;
    while i < start + cases {
        let end = (i + batch).min(start + cases);
        out.push((i..end).map(|k| generate_case(cfg.seed, k, &generator_for(k, &cfg.gens))).collect());
        i = end;
    }
    out
}

/// Runs all batches on `jobs` worker threads and removes the scratch directories. An I/O error ends the run
/// (`Shared::fail`) and a panicking worker is reported the same way, so the summary of what ran is still printed.
pub fn run_all(cfg: &Config, batches: Vec<Vec<Case>>, jobs: usize) -> Shared {
    let sh = Shared::new();
    sh.stats().baseline_active = cfg.baseline.is_some();
    let queue = Mutex::new(VecDeque::from(batches));
    let total = queue.lock().unwrap_or_else(|e| e.into_inner()).len();
    let done = AtomicU64::new(0);
    std::thread::scope(|s| {
        let workers: Vec<_> = (0..jobs.max(1))
            .map(|_| {
                s.spawn(|| loop {
                    if sh.stop.load(Ordering::SeqCst) {
                        break;
                    }
                    let next = queue.lock().unwrap_or_else(|e| e.into_inner()).pop_front();
                    let Some(b) = next else { break };
                    let (first, last) = (b[0].index, b[b.len() - 1].index);
                    process_batch(cfg, &sh, b);
                    let n = done.fetch_add(1, Ordering::SeqCst) + 1;
                    eprintln!("[{n}/{total}] batch cases {first}..={last} done");
                })
            })
            .collect();
        for w in workers {
            if w.join().is_err() {
                sh.fail("internal error: a worker thread panicked (see the panic message above)".to_string());
            }
        }
    });
    remove_scratch(cfg, &sh);
    sh
}
