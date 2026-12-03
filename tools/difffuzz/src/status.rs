//! Purpose:
//! Owns the exit status of a run and the up-front checks that decide whether a run can judge anything.
//!
//! Called from:
//! - `main.rs`.
//!
//! Key details:
//! - 0: the run completed, at least one case reached a verdict, nothing was saved.
//! - 1: at least one finding was saved (any class, PHP-INVALID included). With `--baseline`: at least one case is
//!   not in the baseline.
//! - 2: usage or bad argument.
//! - 3: the run could not judge anything: php or the compiler cannot be started, the output directory cannot be
//!   created or written, a finding could not be saved, or no case reached a verdict (everything was refused).

use crate::engine::Stats;
use std::path::Path;
use std::process::Command;

/// The run completed and nothing was saved.
pub const CLEAN: i32 = 0;
/// At least one finding was saved.
pub const FINDINGS: i32 = 1;
/// Usage or bad argument.
pub const USAGE: i32 = 2;
/// The run could not judge anything.
pub const UNABLE: i32 = 3;

/// Checks that `tool` can be started (any exit status counts, only a failure to spawn does not); `name` is
/// the role (`php`, `elephc`) quoted in the message.
fn can_start(name: &str, tool: &Path, arg: &str) -> Result<(), String> {
    Command::new(tool).arg(arg).output().map(|_| ()).map_err(|e| format!("cannot start {name} ({}): {e}", tool.display()))
}

/// Checks that php can be started.
pub fn check_php(php: &Path) -> Result<(), String> {
    can_start("php", php, "-v")
}

/// Checks that php and the compiler can be started, php first.
pub fn check_tools(php: &Path, elephc: &Path) -> Result<(), String> {
    check_php(php)?;
    can_start("the elephc compiler", elephc, "--version")
}

/// Number of cases that reached a verdict: both sides ran (or the compiler crashed on them), unlike refused and
/// php-invalid cases.
pub fn judged(st: &Stats) -> usize {
    st.by_gen
        .values()
        .map(|c| c.identical + c.mismatch + c.unconfirmed + c.batch_only + c.crash + c.timeout + c.stderr + c.compiler_crash + c.compiler_timeout + c.known_judged)
        .sum()
}

/// Number of cases that are not in the baseline (every difference, refused and php-invalid case of the run
/// whose key the baseline lacks).
pub fn new_entries(st: &Stats) -> usize {
    st.entries.values().filter(|e| !e.known).count()
}

/// Exit status of a completed run: 3 when a save failed or no case was judged, else 1 when something was saved.
/// With a baseline, 1 means a case that is not in it, whatever was saved.
pub fn exit_status(st: &Stats) -> i32 {
    if !st.save_errors.is_empty() || st.fatal.is_some() {
        UNABLE
    } else if st.baseline_active && new_entries(st) > 0 {
        FINDINGS
    } else if !st.baseline_active && !st.saved.is_empty() {
        FINDINGS
    } else if judged(st) == 0 {
        UNABLE
    } else {
        CLEAN
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Counts;

    /// Statistics holding one generator with the given counters.
    fn stats(c: Counts) -> Stats {
        let mut st = Stats::default();
        st.by_gen.insert("t".into(), c);
        st
    }

    /// A completed run with verdicts and nothing saved is 0; a saved finding is 1; a failed save or no verdict is 3.
    #[test]
    fn exit_status_follows_the_documented_table() {
        assert_eq!(exit_status(&stats(Counts { identical: 3, ..Counts::default() })), CLEAN);
        let mut saved = stats(Counts { identical: 3, ..Counts::default() });
        saved.saved.push("dir [MISMATCH] t".into());
        assert_eq!(exit_status(&saved), FINDINGS);
        assert_eq!(exit_status(&stats(Counts { refused: 3, ..Counts::default() })), UNABLE);
        assert_eq!(exit_status(&stats(Counts { refused: 2, php_invalid: 1, ..Counts::default() })), UNABLE);
        let mut failed = stats(Counts { identical: 3, ..Counts::default() });
        failed.saved.push("dir [MISMATCH] t".into());
        failed.save_errors.push("cannot save".into());
        assert_eq!(exit_status(&failed), UNABLE);
    }

    /// A tool that cannot be started is named in the message, php before the compiler.
    #[test]
    fn missing_tools_are_named() {
        crate::testkit::require_php();
        let missing = Path::new("/nonexistent/tool");
        let e = check_tools(missing, Path::new("elephc")).unwrap_err();
        assert!(e.contains("php") && e.contains("/nonexistent/tool"), "{e}");
        let e = check_tools(Path::new("php"), missing).unwrap_err();
        assert!(e.contains("elephc compiler") && e.contains("/nonexistent/tool"), "{e}");
    }
}
