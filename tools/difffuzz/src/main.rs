//! Purpose:
//! Command-line entry point of `difffuzz`, the differential fuzzer that compares real php with elephc-compiled programs.
//!
//! Called from:
//! - Developers and CI scripts: `difffuzz --seed 1 --cases 200 --batch 20`.
//!
//! Key details:
//! - `--seed N --case I --emit` prints the single program for case I, exactly as it is generated in a run.
//! - Cases are deterministic functions of `(seed, index, generator list)`; batches only group them.
//! - Prints a summary with counts per class and generator, the top refusal messages and the saved findings,
//!   and exits with the status documented in `status.rs`.

mod args;
mod baseline;
mod engine;
mod findings;
mod gen;
mod logdump;
mod minimize;
mod prescreen;
mod prng;
mod program;
mod report;
mod runner;
mod status;
mod store;
mod verdict;

#[cfg(test)]
mod baseline_tests;
#[cfg(test)]
mod cli_tests;
#[cfg(test)]
mod engine_tests;
#[cfg(test)]
mod gen_tests;
#[cfg(test)]
mod testkit;

use args::{enabled, parse_args, usage_text, Opts};
use engine::{build_batches, run_all, Config};
use runner::Tools;
use std::time::Duration;

/// Generator debugging mode: runs every case under php alone, one after the other, and lists those php rejects.
/// Returns the exit status: 0 when php rejects none, 1 when it rejects some, 3 when it cannot work.
fn php_check(o: &Opts, gens: &[String]) -> i32 {
    let tools = Tools { elephc: o.elephc.clone(), php: o.php.clone(), timeout: Duration::from_secs(o.timeout), compile_timeout: Duration::from_secs(1) };
    let dir = o.out.join("phpcheck");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        eprintln!("difffuzz: cannot create {}: {e}", dir.display());
        return status::UNABLE;
    }
    let (mut bad, mut total) = (0, 0);
    for idx in o.start..o.start + o.cases {
        let g = gen::generator_for(idx, gens);
        let case = gen::generate_case(o.seed, idx, &g);
        let f = dir.join(format!("c{idx}.php"));
        if let Err(e) = std::fs::write(&f, program::render(&[case])) {
            eprintln!("difffuzz: cannot write {}: {e}", f.display());
            let _ = std::fs::remove_dir_all(&dir);
            return status::UNABLE;
        }
        total += 1;
        for args in [&[][..], &["x", "y"][..]] {
            let r = runner::run_php(&tools, &f, args, &dir);
            if r.code != Some(0) || !r.stderr.is_empty() {
                bad += 1;
                let line = String::from_utf8_lossy(&r.stderr).lines().next().unwrap_or("").replace(&dir.display().to_string(), "");
                println!("INVALID {g} case {idx} argv={args:?}: {line}");
                break;
            }
        }
    }
    println!("php-check: {bad} invalid of {total}");
    let _ = std::fs::remove_dir_all(&dir);
    if bad == 0 {
        status::CLEAN
    } else {
        status::FINDINGS
    }
}

/// Writes the baseline describing a run to `path`, creating its directory when needed.
fn write_baseline_file(path: &std::path::Path, entries: &std::collections::BTreeMap<String, baseline::Entry>) -> Result<(), String> {
    if let Some(dir) = path.parent().filter(|d| !d.as_os_str().is_empty()) {
        std::fs::create_dir_all(dir).map_err(|e| format!("--write-baseline: cannot create {}: {e}", dir.display()))?;
    }
    std::fs::write(path, baseline::render(entries)).map_err(|e| format!("--write-baseline: cannot write {}: {e}", path.display()))
}

/// Program entry point: the exit status is the one `run` returns.
fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    std::process::exit(run(&args));
}

/// Runs the command line `args` (without the program name), prints the summary and returns the exit status.
fn run(args: &[String]) -> i32 {
    let mut summary = String::new();
    let code = run_collecting(args, &mut summary);
    print!("{summary}");
    code
}

/// Runs the command line and returns the exit status; the end-of-run summary is appended to `summary`, not printed.
fn run_collecting(args: &[String], summary: &mut String) -> i32 {
    let parsed = parse_args(args).and_then(|o| enabled(&o.gen).map(|gens| (o, gens)));
    let (o, gens) = match parsed {
        Ok(p) => p,
        Err(msg) => {
            eprintln!("difffuzz: {msg}\n{}", usage_text());
            return status::USAGE;
        }
    };
    if let (true, Some(idx)) = (o.emit, o.case) {
        let case = gen::generate_case(o.seed, idx, &gen::generator_for(idx, &gens));
        print!("{}", program::render(&[case]));
        return status::CLEAN;
    }
    let baseline = match o.baseline.as_deref().map(baseline::load).transpose() {
        Ok(b) => b,
        Err(msg) => {
            eprintln!("difffuzz: {msg}\n{}", usage_text());
            return status::USAGE;
        }
    };
    let started = if o.php_check { status::check_php(&o.php) } else { status::check_tools(&o.php, &o.elephc) };
    if let Err(msg) = started {
        eprintln!("difffuzz: {msg}");
        return status::UNABLE;
    }
    if let Err(e) = std::fs::create_dir_all(&o.out) {
        eprintln!("difffuzz: cannot create the output directory {}: {e}", o.out.display());
        return status::UNABLE;
    }
    if o.php_check {
        return php_check(&o, &gens);
    }
    let write_baseline = o.write_baseline.clone();
    let (print_new, print_baseline, github_log) = (o.print_new, o.print_baseline, o.github_log);
    let cfg = Config {
        seed: o.seed,
        gens,
        tools: Tools { elephc: o.elephc, php: o.php, timeout: Duration::from_secs(o.timeout), compile_timeout: Duration::from_secs(o.compile_timeout) },
        out: o.out,
        min_budget: o.min_budget,
        keep_going: o.keep_going,
        gen_arg: o.gen,
        baseline,
    };
    let (start, count) = match o.case {
        Some(c) => (c, 1),
        None => (o.start, o.cases),
    };
    let batches = build_batches(&cfg, start, count, o.batch);
    let sh = run_all(&cfg, batches, o.jobs);
    let st = sh.stats();
    let complete = !sh.stop.load(std::sync::atomic::Ordering::SeqCst);
    summary.push_str(&report::summary(&st, cfg.baseline.as_ref(), complete));
    let mut code = status::exit_status(&st);
    if let Some(msg) = &st.fatal {
        eprintln!("difffuzz: the run was ended early: {msg}");
    } else if code == status::UNABLE && st.save_errors.is_empty() {
        eprintln!("difffuzz: no case reached a verdict (everything was refused or php-invalid)");
    }
    summary.push_str(&logdump::new_findings(&st, print_new, github_log));
    if let Some(path) = &write_baseline {
        if !complete {
            eprintln!("difffuzz: --write-baseline: {} not written, the run ended early so it does not describe every case", path.display());
        } else if let Err(e) = write_baseline_file(path, &st.entries) {
            eprintln!("difffuzz: {e}");
            code = status::UNABLE;
        } else if print_baseline && status::new_entries(&st) > 0 {
            summary.push_str(&logdump::baseline_block(&baseline::render(&st.entries), github_log));
        }
    }
    code
}
