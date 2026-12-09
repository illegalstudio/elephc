//! Purpose:
//! In-process identity gate for checker restart strategies: runs the active strategy and the
//! reference full restart on the same program and compares the complete `CheckResult`.
//!
//! Called from:
//! - `crate::types::checker::check_types_on_compiler_stack`, when `ELEPHC_CHECK_GATE` is set.
//!
//! Key details:
//! - The comparison covers everything `CheckResult` carries (types, signatures, warnings and
//!   diagnostics in order, widened references, guard sites), through its `Debug` text.
//! - Hash-map iteration order may legitimately differ between strategies that reach the same
//!   contents by different histories, so a text difference is retried as a multiset of lines,
//!   with the order-sensitive parts (warnings, errors) still compared exactly.
//! - A difference panics in debug builds and is reported on stderr in release builds.

use crate::errors::CompileError;
use crate::types::CheckResult;

/// Whether the gate was requested through the environment.
pub(super) fn enabled() -> bool {
    #[cfg(test)]
    if FORCE_GATE.with(|force| force.get()) {
        return true;
    }
    std::env::var_os("ELEPHC_CHECK_GATE").is_some()
}

/// Turns the gate on for the current test thread only, without touching the process environment.
#[cfg(test)]
pub(crate) fn force_on_this_thread() {
    FORCE_GATE.with(|force| force.set(true));
}

#[cfg(test)]
thread_local! {
    static FORCE_GATE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Debug text of a result with the synthetic span lines made comparable.
///
/// Synthetic nodes take lines from a process-wide counter that two checks of one program do not
/// share, so a value of one million or more only says "synthetic", never which one.
fn comparable_text(result: &CheckResult) -> String {
    format!("{result:#?}")
        .lines()
        .map(|line| match line.split_once("line: ") {
            Some((head, tail))
                if tail.trim_end_matches(',').parse::<u64>().is_ok_and(|n| n >= 1_000_000) =>
            {
                format!("{head}line: SYNTHETIC,")
            }
            _ => line.to_string(),
        })
        .collect::<Vec<_>>()
        .join("\n")
}

// Number of gate comparisons made on this thread, so tests can see that the gate really ran.
#[cfg(test)]
thread_local! {
    pub(crate) static GATE_COMPARISONS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
}

/// Describes the first difference between two results, or `None` when they are identical.
pub(super) fn first_difference(
    active: &Result<CheckResult, CompileError>,
    reference: &Result<CheckResult, CompileError>,
) -> Option<String> {
    match (active, reference) {
        (Ok(left), Ok(right)) => {
            let (left_text, right_text) = (comparable_text(left), comparable_text(right));
            if left_text == right_text {
                return None;
            }
            if format!("{:?}", left.warnings) != format!("{:?}", right.warnings) {
                return Some("warnings differ (content or order)".to_string());
            }
            let mut left_lines: Vec<&str> = left_text.lines().collect();
            let mut right_lines: Vec<&str> = right_text.lines().collect();
            left_lines.sort_unstable();
            right_lines.sort_unstable();
            if left_lines == right_lines {
                // Same facts in another order, which hash-map iteration allows.
                return None;
            }
            let differing = left_lines.iter().zip(right_lines.iter()).find(|(l, r)| l != r);
            Some(format!("CheckResult differs: {:?}", differing))
        }
        (Err(left), Err(right)) => {
            let (left_text, right_text) = (format!("{:?}", left.flatten()), format!("{:?}", right.flatten()));
            (left_text != right_text).then(|| format!("diagnostics differ:\n{left_text}\nvs\n{right_text}"))
        }
        (Ok(_), Err(_)) => Some("active strategy accepted a program the reference refused".to_string()),
        (Err(_), Ok(_)) => Some("active strategy refused a program the reference accepted".to_string()),
    }
}

/// Compares both results and reports a difference: a panic with `debug_assertions`, stderr otherwise.
pub(super) fn assert_identical(
    active: &Result<CheckResult, CompileError>,
    reference: &Result<CheckResult, CompileError>,
) {
    #[cfg(test)]
    GATE_COMPARISONS.with(|count| count.set(count.get() + 1));
    if let Some(difference) = first_difference(active, reference) {
        let message = format!("[elephc-check-gate] restart strategy diverged from the full restart: {difference}");
        if cfg!(debug_assertions) {
            panic!("{message}");
        }
        eprintln!("{message}");
    }
}
