//! Purpose:
//! Owns terminal progress/decoration state for the CLI: one live spinner per
//! compile phase, persistent completed-phase lines, and the single "decorated
//! vs. plain" switch used by diagnostics and `--timings`.
//!
//! Called from:
//! - `crate::pipeline::compile()` at every phase boundary and terminal
//!   success/failure point.
//! - `crate::errors::report` and `crate::timings` read `is_decorated()` to match
//!   the same on/off switch.
//!
//! Key details:
//! - State is process-global (`OnceLock`), set exactly once by `init()` at the
//!   very start of `compile()`, mirroring the existing `codegen::set_null_repr`/
//!   `strict_php::set_enabled` global-setup pattern in this codebase.
//! - A phase bar is finished and left in the terminal only after its matching
//!   `CompileTimings::record_since()` call reports successful completion.

#![allow(dead_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use indicatif::{ProgressBar, ProgressStyle};

static DECORATED: OnceLock<bool> = OnceLock::new();
static BAR: OnceLock<Mutex<Option<ProgressBar>>> = OnceLock::new();
static CURRENT_PHASE: OnceLock<Mutex<Option<String>>> = OnceLock::new();
static FAILURE_TRAIL_PRINTED: AtomicBool = AtomicBool::new(false);
/// Routes the final success line to stderr when stdout belongs to a launched program.
static SUCCESS_TO_STDERR: AtomicBool = AtomicBool::new(false);

/// Reserves stdout for the program `elephc run` is about to launch.
///
/// The compiler's own completion line moves to stderr; without this,
/// `elephc run app.php > out.json` prepends `Compiled '...'` to the program's output.
pub(crate) fn route_success_to_stderr() {
    SUCCESS_TO_STDERR.store(true, Ordering::SeqCst);
}

/// Decides whether this run gets spinner/color/event decoration: never when
/// `--quiet` was passed, otherwise only when stderr is an interactive terminal.
fn compute_decorated(quiet: bool, stderr_is_term: bool) -> bool {
    !quiet && stderr_is_term
}

/// Initializes the global progress/decoration state. Must be called exactly
/// once, before any other function in this module, from `pipeline::compile()`.
pub(crate) fn init(quiet: bool) {
    let decorated = compute_decorated(quiet, console::Term::stderr().is_term());
    let _ = DECORATED.set(decorated);
    let _ = BAR.set(Mutex::new(None));
    let _ = CURRENT_PHASE.set(Mutex::new(None));
    FAILURE_TRAIL_PRINTED.store(false, std::sync::atomic::Ordering::SeqCst);
}

/// Locks the active progress-bar slot, recovering its state after a poisoned lock.
fn bar_slot() -> MutexGuard<'static, Option<ProgressBar>> {
    BAR.get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Locks the phase name currently being worked on, recovering a poisoned lock.
fn current_phase() -> MutexGuard<'static, Option<String>> {
    CURRENT_PHASE
        .get_or_init(|| Mutex::new(None))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Updates the live spinner's message to the current compile phase name.
/// No-op when not decorated.
pub(crate) fn phase(name: &str) {
    if !is_decorated() {
        return;
    }
    *current_phase() = Some(name.to_string());
    let pb = ProgressBar::new_spinner();
    let template = format!("{{spinner:{}}} {{msg}}", crate::terminal_style::spinner_spec());
    let style = ProgressStyle::with_template(&template).unwrap_or_else(|_| {
        ProgressStyle::with_template("{spinner:.yellow.bold} {msg}")
            .expect("the fallback spinner template is valid")
    });
    let style = if crate::terminal_style::is_ascii() {
        style.tick_chars("|/-\\")
    } else {
        style
    };
    pb.set_style(style);
    pb.set_message(phase_label(name).to_string());
    pb.enable_steady_tick(Duration::from_millis(80));

    let mut slot = bar_slot();
    if let Some(previous) = slot.replace(pb) {
        previous.finish_and_clear();
    }
}

/// Replaces the active spinner with a persistent completed-phase line.
///
/// No-op in plain mode. A missing bar is tolerated so compiler errors and
/// nonstandard early-return paths never turn progress rendering into a
/// compilation failure.
pub(crate) fn finish_phase(name: &str, elapsed: Duration) {
    if !is_decorated() {
        return;
    }
    *current_phase() = None;
    let Some(pb) = bar_slot().take() else {
        return;
    };
    pb.finish_and_clear();
    eprintln!("{}", format_completed_phase(name, elapsed));
}

/// Runs `action` with the live spinner cleared, then redraws it.
///
/// Warnings that print several lines mid-phase use this so the spinner does not
/// interleave with the snippet; without an active bar it simply runs the action.
pub(crate) fn suspend<F: FnOnce()>(action: F) {
    let slot = bar_slot();
    let Some(pb) = slot.as_ref() else {
        drop(slot);
        action();
        return;
    };
    pb.suspend(action);
}

/// Clears the live spinner and marks the phase that failed, once per process.
///
/// Completed phases were already printed as they finished; this closes the trail with the
/// failing phase before the diagnostic itself so a failure names where it happened.
pub(crate) fn failure() {
    use std::sync::atomic::Ordering;
    if !is_decorated() {
        return;
    }
    if FAILURE_TRAIL_PRINTED.swap(true, Ordering::SeqCst) {
        return;
    }
    let current = current_phase().take();
    clear();
    if let Some(name) = current {
        eprintln!("{}", format_failed_phase(&name));
    }
}

/// Formats the failing phase line that closes the completed-phase trail.
fn format_failed_phase(name: &str) -> String {
    format!(
        "{} {}",
        crate::terminal_style::paint_err(
            crate::terminal_style::Role::Error,
            crate::terminal_style::glyph(crate::terminal_style::Glyph::Cross),
        ),
        phase_label(name)
    )
}

/// Stops and clears the live spinner, e.g. before a fatal error is reported or
/// before a final success line is printed, so neither interleaves with a
/// mid-animation spinner frame. No-op when not decorated.
pub(crate) fn clear() {
    if let Some(pb) = bar_slot().take() {
        pb.finish_and_clear();
    }
}

/// Whether this run is decorated (spinner/colors/symbols/event lines). Read by
/// `errors::report` and `timings::CompileTimings::report` (Tasks 3/4) to match
/// this switch.
pub(crate) fn is_decorated() -> bool {
    !crate::errors::sink::is_collecting() && *DECORATED.get().unwrap_or(&false)
}

/// Prints a cargo-style event line, e.g. a bridge library discovered by the
/// linker.
///
/// Uses the active progress bar when present so its animation stays intact,
/// otherwise writes directly to stderr between two completed phases. No-op in
/// plain mode.
pub(crate) fn event(verb: &str, detail: &str) {
    if !is_decorated() {
        return;
    }
    let line = format_event(verb, detail);
    if let Some(pb) = bar_slot().as_ref() {
        pb.println(line);
    } else {
        eprintln!("{line}");
    }
}

/// Clears the spinner (if any) and prints the final success line. Decorated
/// output adds a green checkmark and elapsed seconds; plain output is exactly
/// `message`, matching today's `println!("Compiled '{}' -> '{}'", ...)` text.
pub(crate) fn finish_ok(message: &str, elapsed: Duration) {
    // A library compilation returns its outcome to the caller instead of announcing it.
    if crate::errors::sink::is_collecting() {
        return;
    }
    clear();
    let to_stderr = SUCCESS_TO_STDERR.load(Ordering::SeqCst);
    let unicode = !crate::terminal_style::is_ascii()
        && if to_stderr {
            crate::terminal_style::stderr_colors_enabled()
        } else {
            crate::terminal_style::stdout_colors_enabled()
        };
    let line = format_success_with(message, elapsed, is_decorated(), unicode, to_stderr);
    if to_stderr {
        eprintln!("{line}");
    } else {
        println!("{line}");
    }
}

/// Formats a cargo-style event line with an aligned, decorated verb.
fn format_event(verb: &str, detail: &str) -> String {
    let padded = format!("{verb:>12}");
    format!(
        "{} {}",
        crate::terminal_style::paint_err(crate::terminal_style::Role::Link, &padded),
        detail
    )
}

/// Translates stable internal phase identifiers into action-oriented CLI text.
pub(crate) fn phase_label(name: &str) -> &str {
    match name {
        "read" => "Reading source",
        "tokenize" => "Tokenizing source",
        "parse" => "Parsing program",
        "magic-constants" => "Expanding magic constants",
        "autoload-build" => "Building autoload index",
        "resolve" => "Resolving includes",
        "pdo-prelude" => "Configuring PDO support",
        "mysqli-prelude" => "Configuring mysqli support",
        "tz-prelude" => "Configuring timezone support",
        "list-id-prelude" => "Loading timezone identifiers",
        "var-export-prelude" => "Configuring var_export()",
        "opcache-prelude" => "Configuring OPcache",
        "image-prelude" => "Configuring image support",
        "hash-prelude" => "Configuring hash support",
        "web-prelude" => "Configuring web runtime",
        "version-prelude" => "Applying PHP version profile",
        "response-prelude" => "Configuring response headers",
        "pcre-prelude" => "Configuring preg_grep()",
        "name-resolve" => "Resolving names",
        "autoload-run" => "Discovering autoloaded symbols",
        "opcache-manifest-bake" => "Baking OPcache manifest",
        "opt-fold" => "Folding constants",
        "typecheck" => "Checking types",
        "exports-scan" => "Discovering exports",
        "opt-prop" => "Propagating constants",
        "opt-post" => "Pruning constant branches",
        "opt-norm" => "Normalizing control flow",
        "dce" => "Eliminating dead code",
        "decl-reach" => "Pruning unreachable declarations",
        "ir-lower" => "Lowering program to EIR",
        "ir-opt" => "Optimizing EIR",
        "ir-print" => "Rendering EIR",
        "runtime-cache" => "Preparing runtime object",
        "codegen" => "Generating native code",
        "write-asm" => "Writing assembly",
        "source-map" => "Writing source map",
        "php-extension-link" => "Linking PHP extension",
        "assemble" => "Assembling object file",
        "link" => "Linking native output",
        _ => name,
    }
}

/// Formats one successful phase with an adaptive millisecond/second duration.
fn format_completed_phase(name: &str, elapsed: Duration) -> String {
    format!(
        "{} {} ({})",
        crate::terminal_style::paint_err(
            crate::terminal_style::Role::Success,
            crate::terminal_style::glyph(crate::terminal_style::Glyph::Check),
        ),
        phase_label(name),
        format_phase_duration(elapsed),
    )
}

/// Formats short phases in milliseconds and longer phases in seconds.
pub(crate) fn format_phase_duration(elapsed: Duration) -> String {
    if elapsed < Duration::from_secs(1) {
        format!("{:.2} ms", elapsed.as_secs_f64() * 1000.0)
    } else {
        format!("{:.2} s", elapsed.as_secs_f64())
    }
}

/// Formats the terminal success message, preserving the historical plain form.
fn format_success(message: &str, elapsed: Duration, decorated: bool) -> String {
    let unicode = !crate::terminal_style::is_ascii()
        && crate::terminal_style::stdout_colors_enabled();
    format_success_with(message, elapsed, decorated, unicode, false)
}

/// Formats the success line with an explicit Unicode/ASCII arrow choice.
fn format_success_with(
    message: &str,
    elapsed: Duration,
    decorated: bool,
    unicode: bool,
    to_stderr: bool,
) -> String {
    if !decorated {
        return message.to_string();
    }
    let paint = |role, text: &str| {
        if to_stderr {
            crate::terminal_style::paint_err(role, text)
        } else {
            crate::terminal_style::paint(role, text)
        }
    };
    let message = if unicode {
        message.replace(
            " -> ",
            &format!(" {} ", paint(crate::terminal_style::Role::Muted, "\u{2192}")),
        )
    } else {
        message.to_string()
    };
    let duration = paint(
        crate::terminal_style::Role::Muted,
        &format!("({:.2}s)", elapsed.as_secs_f64()),
    );
    format!(
        "{} {} {}",
        paint(
            crate::terminal_style::Role::Success,
            crate::terminal_style::glyph(crate::terminal_style::Glyph::Check),
        ),
        message,
        duration
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Suspending with no active spinner still runs the action exactly once.
    #[test]
    fn suspend_without_a_spinner_runs_the_action() {
        let mut calls = 0;
        suspend(|| calls += 1);
        assert_eq!(calls, 1);
    }

    /// Verifies `--quiet` forces non-decorated output even on a real terminal.
    #[test]
    fn quiet_forces_non_decorated_regardless_of_terminal() {
        assert!(!compute_decorated(true, true));
        assert!(!compute_decorated(true, false));
    }

    /// Verifies decoration follows terminal detection when `--quiet` is absent.
    #[test]
    fn non_quiet_follows_terminal_detection() {
        assert!(compute_decorated(false, true));
        assert!(!compute_decorated(false, false));
    }

    /// Verifies plain-mode success text is byte-identical to the historical format.
    #[test]
    fn plain_success_message_is_unchanged() {
        let msg = format_success("Compiled 'a.php' -> 'a'", Duration::from_millis(420), false);
        assert_eq!(msg, "Compiled 'a.php' -> 'a'");
    }

    /// Verifies decorated success text uses the Ember arrow and elapsed suffix.
    #[test]
    fn decorated_success_message_uses_the_unicode_arrow() {
        let msg = format_success_with(
            "Compiled 'a.php' -> 'a'",
            Duration::from_millis(420),
            true,
            true,
            false,
        );
        assert!(msg.contains("Compiled 'a.php'"));
        assert!(msg.contains('\u{2192}'));
        assert!(msg.contains("0.42s"));
    }

    /// Verifies a decorated run with color disabled keeps the ASCII arrow.
    #[test]
    fn decorated_success_without_color_keeps_the_ascii_arrow() {
        let msg = format_success(
            "Compiled 'a.php' -> 'a'",
            Duration::from_millis(420),
            true,
        );
        assert!(msg.contains("Compiled 'a.php' -> 'a'"), "{msg:?}");
    }

    /// Verifies `--ascii` decorated success keeps the historical ASCII arrow.
    #[test]
    fn decorated_ascii_success_keeps_the_ascii_arrow() {
        let msg = format_success_with(
            "Compiled 'a.php' -> 'a'",
            Duration::from_millis(420),
            true,
            false,
            false,
        );
        assert!(msg.contains("Compiled 'a.php' -> 'a'"));
        assert!(msg.contains("0.42s"));
    }

    /// Verifies the event line names the verb and detail text.
    #[test]
    fn event_line_contains_verb_and_detail() {
        let line = format_event("Linking", "elephc_pdo (auto-detected)");
        assert!(line.contains("Linking"));
        assert!(line.contains("elephc_pdo (auto-detected)"));
    }

    /// Verifies sub-second phases remain readable instead of rounding to zero seconds.
    #[test]
    fn short_phase_duration_uses_milliseconds() {
        assert_eq!(
            format_phase_duration(Duration::from_micros(1_250)),
            "1.25 ms"
        );
    }

    /// Verifies longer phases use the same compact seconds scale as final success.
    #[test]
    fn long_phase_duration_uses_seconds() {
        assert_eq!(format_phase_duration(Duration::from_millis(1_250)), "1.25 s");
    }

    /// Verifies completed phase lines use the friendly label and elapsed duration.
    #[test]
    fn completed_phase_line_contains_name_and_duration() {
        let line = format_completed_phase("typecheck", Duration::from_millis(42));
        assert!(line.contains('\u{2713}'));
        assert!(line.contains("Checking types"));
        assert!(line.contains("42.00 ms"));
    }

    /// Verifies the failure trail names the phase that did not finish.
    #[test]
    fn failed_phase_line_names_the_phase() {
        let line = format_failed_phase("typecheck");
        assert!(line.contains("Checking types"), "{line:?}");
        assert!(line.contains('\u{2717}'), "{line:?}");
    }

    /// Verifies unknown future phases remain visible instead of rendering blank text.
    #[test]
    fn unknown_phase_label_falls_back_to_internal_name() {
        assert_eq!(phase_label("new-phase"), "new-phase");
    }
}
