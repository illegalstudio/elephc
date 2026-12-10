//! Purpose:
//! Parses and validates the command line of `difffuzz` and owns its usage text.
//!
//! Called from:
//! - `main.rs`.
//!
//! Key details:
//! - Every error names the flag at fault; the caller prints it with the usage text and exits 2.
//! - Combinations that cannot mean what they say are refused: `--jobs 0`, `--batch 0`, `--emit` with `--cases`
//!   or `--start`, `--emit` without `--case`, a `--start` + `--cases` range that overflows.
//! - `--php-check` runs the cases one after the other, so it ignores `--jobs` and `--batch` (the usage says so).

use crate::gen;
use std::path::PathBuf;
use std::str::FromStr;

/// Parsed command-line options.
#[derive(Debug)]
pub struct Opts {
    /// Run seed.
    pub seed: u64,
    /// Number of cases.
    pub cases: u64,
    /// Index of the first case.
    pub start: u64,
    /// Single case to run or emit.
    pub case: Option<u64>,
    /// Print the program of `--case` and exit.
    pub emit: bool,
    /// Cases per compiled program.
    pub batch: u64,
    /// The `--gen` argument as typed.
    pub gen: Option<String>,
    /// Worker threads.
    pub jobs: usize,
    /// Seconds for one php or binary run.
    pub timeout: u64,
    /// Seconds for one compile.
    pub compile_timeout: u64,
    /// Output directory.
    pub out: PathBuf,
    /// Compiler path.
    pub elephc: PathBuf,
    /// php path.
    pub php: PathBuf,
    /// Keep going after the first finding.
    pub keep_going: bool,
    /// Probe budget of the minimiser.
    pub min_budget: usize,
    /// Generator debugging mode.
    pub php_check: bool,
    /// Baseline of known differences to compare the run with.
    pub baseline: Option<PathBuf>,
    /// Where to write the baseline that describes this run.
    pub write_baseline: Option<PathBuf>,
    /// Print the saved files of at most this many new baseline entries (0 = none).
    pub print_new: usize,
    /// Print the written baseline file between marker lines when an entry is new.
    pub print_baseline: bool,
    /// Wrap the printed dumps and baseline in GitHub log groups.
    pub github_log: bool,
}

/// The usage text, including the exit statuses and the generator names.
pub fn usage_text() -> String {
    format!(
        "usage: difffuzz [--seed N] [--cases K] [--start I] [--batch B] [--gen a,b] [--jobs J] [--timeout S]\n\
         \x20               [--compile-timeout S] [--out DIR] [--elephc PATH] [--php PATH] [--keep-going] [--min-budget N] [--php-check]\n\
         \x20               [--baseline FILE] [--write-baseline FILE] [--print-new N] [--print-baseline] [--github-log]\n\
         \x20      difffuzz --seed N --case I [--gen a,b] --emit\n\
         --jobs and --batch must be at least 1; --emit takes --seed, --case and --gen only.\n\
         --baseline FILE: cases listed in FILE are known and not saved; with it, exit 1 means a case not in FILE.\n\
         --write-baseline FILE: write the baseline that describes this run.\n\
         --print-new N: with --baseline, print the saved files of at most N new entries (each file capped at 200 lines, 16 KiB).\n\
         --print-baseline: with --write-baseline, print the written file between marker lines when an entry is new.\n\
         --github-log: wrap what --print-new and --print-baseline print in ::group:: lines (for a GitHub Actions log).\n\
         --php-check runs the cases one after the other: it ignores --jobs and --batch.\n\
         exit status: 0 completed with verdicts and nothing saved; 1 a finding was saved (any class);\n\
         \x20            2 usage or bad argument; 3 nothing could be judged (php or the compiler cannot start,\n\
         \x20            the output directory is unusable, a finding could not be saved, or every case was refused).\n\
         \x20            --php-check: 0 none rejected, 1 some rejected, 3 php cannot start; --emit: 0.\n\
         generators: {}",
        gen::GENERATORS.iter().map(|g| g.name).collect::<Vec<_>>().join(", ")
    )
}

/// Parses the value of `flag` as a number.
fn number<T: FromStr>(flag: &str, value: &str) -> Result<T, String> {
    value.parse().map_err(|_| format!("{flag}: expected a non-negative integer, got '{value}'"))
}

/// Parses and validates the command line (without the program name).
pub fn parse_args(args: &[String]) -> Result<Opts, String> {
    let mut o = Opts {
        seed: 1,
        cases: 100,
        start: 0,
        case: None,
        emit: false,
        batch: 10,
        gen: None,
        jobs: 2,
        timeout: 60,
        compile_timeout: 900,
        out: std::env::temp_dir().join("difffuzz-out"),
        elephc: PathBuf::from(std::env::var("ELEPHC").unwrap_or_else(|_| "elephc".into())),
        php: PathBuf::from("php"),
        keep_going: false,
        min_budget: 40,
        php_check: false,
        baseline: None,
        write_baseline: None,
        print_new: 0,
        print_baseline: false,
        github_log: false,
    };
    let (mut cases_given, mut start_given) = (false, false);
    let mut i = 0;
    while i < args.len() {
        let flag = args[i].as_str();
        let mut value = || -> Result<String, String> {
            i += 1;
            args.get(i).cloned().ok_or_else(|| format!("{flag}: missing value"))
        };
        match flag {
            "--seed" => o.seed = number(flag, &value()?)?,
            "--cases" => {
                o.cases = number(flag, &value()?)?;
                cases_given = true;
            }
            "--start" => {
                o.start = number(flag, &value()?)?;
                start_given = true;
            }
            "--case" => o.case = Some(number(flag, &value()?)?),
            "--emit" => o.emit = true,
            "--batch" => o.batch = number(flag, &value()?)?,
            "--gen" => o.gen = Some(value()?),
            "--jobs" => o.jobs = number(flag, &value()?)?,
            "--timeout" => o.timeout = number(flag, &value()?)?,
            "--compile-timeout" => o.compile_timeout = number(flag, &value()?)?,
            "--out" => o.out = PathBuf::from(value()?),
            "--elephc" => o.elephc = PathBuf::from(value()?),
            "--php" => o.php = PathBuf::from(value()?),
            "--keep-going" => o.keep_going = true,
            "--php-check" => o.php_check = true,
            "--min-budget" => o.min_budget = number(flag, &value()?)?,
            "--baseline" => o.baseline = Some(PathBuf::from(value()?)),
            "--write-baseline" => o.write_baseline = Some(PathBuf::from(value()?)),
            "--print-new" => o.print_new = number(flag, &value()?)?,
            "--print-baseline" => o.print_baseline = true,
            "--github-log" => o.github_log = true,
            other => return Err(format!("unknown option: {other}")),
        }
        i += 1;
    }
    if o.jobs == 0 {
        return Err("--jobs: must be at least 1".into());
    }
    if o.batch == 0 {
        return Err("--batch: must be at least 1".into());
    }
    if o.print_new > 0 && o.baseline.is_none() {
        return Err("--print-new: needs --baseline FILE (it prints the entries that are not in it)".into());
    }
    if o.print_baseline && o.write_baseline.is_none() {
        return Err("--print-baseline: needs --write-baseline FILE".into());
    }
    if o.emit {
        if o.case.is_none() {
            return Err("--emit: needs --case I".into());
        }
        if cases_given || start_given {
            return Err("--emit: cannot be combined with --cases or --start (it prints the one case given by --case)".into());
        }
    } else if o.start.checked_add(o.cases).is_none() {
        return Err(format!("--start {} + --cases {} overflows", o.start, o.cases));
    }
    if let Some(c) = o.case {
        if c.checked_add(1).is_none() {
            return Err(format!("--case {c}: out of range"));
        }
    }
    Ok(o)
}

/// Resolves the enabled generator names (all by default); an unknown name is an error naming `--gen`.
pub fn enabled(gen: &Option<String>) -> Result<Vec<String>, String> {
    match gen {
        None => Ok(gen::GENERATORS.iter().map(|g| g.name.to_string()).collect()),
        Some(s) => {
            let v: Vec<String> = s.split(',').map(|x| x.trim().to_string()).collect();
            for n in &v {
                if !gen::GENERATORS.iter().any(|g| g.name == n) {
                    return Err(format!("--gen: unknown generator '{n}'"));
                }
            }
            Ok(v)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Parses a whitespace-separated command line.
    fn parse(line: &str) -> Result<Opts, String> {
        parse_args(&line.split_whitespace().map(String::from).collect::<Vec<_>>())
    }

    /// An unknown flag and a bad value name the flag.
    #[test]
    fn errors_name_the_flag() {
        assert!(parse("--bogus").unwrap_err().contains("--bogus"));
        let e = parse("--seed abc").unwrap_err();
        assert!(e.contains("--seed") && e.contains("abc"), "{e}");
        assert!(parse("--cases").unwrap_err().contains("--cases"));
        assert!(enabled(&Some("values,nope".into())).unwrap_err().contains("nope"));
    }

    /// Values that silently became 1 are refused.
    #[test]
    fn zero_jobs_and_batch_are_refused() {
        assert!(parse("--jobs 0").unwrap_err().contains("--jobs"));
        assert!(parse("--batch 0").unwrap_err().contains("--batch"));
        assert!(parse("--jobs 1 --batch 1").is_ok());
    }

    /// `--emit` takes a case and nothing that selects a range.
    #[test]
    fn emit_refuses_ranges() {
        assert!(parse("--emit").unwrap_err().contains("--case"));
        assert!(parse("--emit --case 3 --cases 5").unwrap_err().contains("--cases"));
        assert!(parse("--emit --case 3 --start 5").unwrap_err().contains("--start"));
        assert!(parse("--emit --case 3 --seed 9 --gen values").is_ok());
    }

    /// A range that overflows is refused instead of panicking in debug builds.
    #[test]
    fn overflowing_range_is_refused() {
        let e = parse("--start 18446744073709551615 --cases 5").unwrap_err();
        assert!(e.contains("--start") && e.contains("--cases"), "{e}");
        assert!(parse("--start 10 --cases 5").is_ok());
    }

    /// The print options need the options they print from.
    #[test]
    fn print_options_need_their_inputs() {
        assert!(parse("--print-new 2").unwrap_err().contains("--baseline"));
        assert!(parse("--print-new 0").is_ok());
        assert!(parse("--print-baseline").unwrap_err().contains("--write-baseline"));
        let o = parse("--print-new 3 --baseline b --print-baseline --write-baseline w --github-log").unwrap();
        assert!(o.print_new == 3 && o.print_baseline && o.github_log);
    }

    /// The usage text lists the exit statuses and says what --php-check ignores.
    #[test]
    fn usage_documents_exit_statuses_and_php_check() {
        let u = usage_text();
        assert!(u.contains("exit status") && u.contains("--php-check runs the cases one after the other"), "{u}");
    }
}
