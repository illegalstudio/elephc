//! Purpose:
//! End-to-end contract tests for the `elephc` command line: help, defaults, exit codes,
//! stdout/stderr, every command family and every usage-error category.
//!
//! Called from:
//! - `cargo test --test cli_tests` through Rust's test harness.
//!
//! Key details:
//! - Every test spawns the compiled binary; no PHP fixture is compiled, so the suite is fast.
//! - `NO_COLOR=1` and `TERM=dumb` keep the captured streams stable.
//! - These tests own process-level behavior (exit status and stream routing); parser field
//!   values are covered by the unit tests in `src/cli.rs` and the command modules.

use std::path::PathBuf;
use std::process::{Command, Output};

/// Locates the `elephc` binary under test.
///
/// `CARGO_BIN_EXE_elephc` is a compile-time path and does not survive a
/// `cargo nextest archive` extraction on a CI shard. Prefer it only when it
/// exists; otherwise use the binary cargo placed next to this test executable
/// (stripping the `deps/` suffix), the same fallback the codegen CLI tests use.
fn elephc_bin() -> PathBuf {
    if let Some(path) = std::env::var_os("CARGO_BIN_EXE_elephc").map(PathBuf::from) {
        if path.exists() {
            return path;
        }
    }
    let mut path = std::env::current_exe().expect("failed to resolve the test executable");
    path.pop();
    if path.ends_with("deps") {
        path.pop();
    }
    path.join("elephc")
}

/// Returns a command for the `elephc` binary under test with stable decoration.
fn elephc() -> Command {
    let mut command = Command::new(elephc_bin());
    command.env("NO_COLOR", "1");
    command.env("TERM", "dumb");
    command
}

/// Runs the binary with `args` and captures stdout, stderr and the exit status.
fn run(args: &[&str]) -> Output {
    elephc().args(args).output().expect("spawn elephc")
}

/// Runs the binary under a pseudo-terminal so terminal-only output can be asserted.
///
/// `script` is the portable way to allocate a PTY: macOS takes the command and its
/// arguments directly, util-linux takes one shell command string.
#[cfg(unix)]
fn run_in_pty(args: &[&str]) -> Output {
    let mut command;
    if cfg!(target_os = "macos") {
        command = Command::new("script");
        command.args(["-q", "-e", "/dev/null"]).arg(elephc_bin()).args(args);
    } else {
        let mut line = vec![shell_quote(&elephc_bin().to_string_lossy())];
        line.extend(args.iter().map(|arg| shell_quote(arg)));
        command = Command::new("script");
        command.args(["-q", "-e", "-c", &line.join(" "), "/dev/null"]);
    }
    command.env("NO_COLOR", "1");
    command.env("TERM", "dumb");
    command.output().expect("spawn script")
}

/// Quotes one argument for the util-linux `script -c` shell string.
#[cfg(unix)]
fn shell_quote(argument: &str) -> String {
    format!("'{}'", argument.replace('\'', "'\\''"))
}

/// Returns stdout as lossy UTF-8.
fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

/// Returns stderr as lossy UTF-8.
fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

/// Asserts a successful run with empty stderr and returns stdout.
fn success(args: &[&str]) -> String {
    let output = run(args);
    assert!(
        output.status.success(),
        "`elephc {}` failed with {:?}: {}",
        args.join(" "),
        output.status.code(),
        stderr(&output)
    );
    assert!(
        stderr(&output).is_empty(),
        "`elephc {}` wrote to stderr: {}",
        args.join(" "),
        stderr(&output)
    );
    stdout(&output)
}

/// Asserts a usage failure: exit 1, empty stdout and a stderr substring.
fn usage_error(args: &[&str], needle: &str) {
    let output = run(args);
    assert_eq!(
        output.status.code(),
        Some(1),
        "`elephc {}` should be a usage error, got {:?}: {}",
        args.join(" "),
        output.status.code(),
        stderr(&output)
    );
    assert!(
        stdout(&output).is_empty(),
        "`elephc {}` wrote to stdout on a usage error: {}",
        args.join(" "),
        stdout(&output)
    );
    let err = stderr(&output);
    assert!(
        err.contains(needle),
        "`elephc {}` stderr\n{err}\ndoes not contain {needle:?}",
        args.join(" ")
    );
}

/// A bare invocation, `--help`, `-h` and `help` all render the same command summary.
#[test]
fn help_entry_points_are_equivalent() {
    let bare = success(&[]);
    for needle in ["Usage: elephc", "BUILD:", "OBSERVE:", "MANAGE:", "help [COMMAND]", "build <source-file>"] {
        assert!(bare.contains(needle), "global help is missing {needle:?}");
    }
    assert_eq!(success(&["--help"]), bare);
    assert_eq!(success(&["-h"]), bare);
    assert_eq!(success(&["help"]), bare);
    assert_eq!(success(&["help", "--help"]), bare);
    assert_eq!(success(&["help", "-h"]), bare);

    let global = bare.split("GLOBAL:").nth(1).expect("GLOBAL section");
    let global = global.split("Examples:").next().expect("GLOBAL body");
    assert!(
        !global.contains("--quiet"),
        "global help must not advertise a flag several commands reject: {global}"
    );
    assert!(success(&["help", "build"]).contains("--quiet"));
    assert!(success(&["help", "repl"]).contains("--quiet"));
}

/// `--version` and `-V` win in any position and print only the version line.
#[test]
fn version_is_global() {
    let expected = format!("elephc {}\n", env!("CARGO_PKG_VERSION"));
    let cases: &[&[&str]] = &[
        &["--version"],
        &["-V"],
        &["build", "--version"],
        &["check", "--version"],
        &["native", "--version"],
        &["extension", "--version"],
        &["repl", "--version"],
        &["test", "--version"],
        &["monitor", "--version"],
        &["help", "--version"],
    ];
    for &args in cases {
        assert_eq!(success(args), expected, "args={args:?}");
    }
}

/// `--mascotte` prints its art before the requested information.
#[test]
fn mascot_precedes_information_output() {
    let text = success(&["--mascotte", "--version"]);
    assert!(text.contains("_ooOoo_"), "the mascot art is missing: {text:?}");
    assert!(text.contains(&format!("elephc {}", env!("CARGO_PKG_VERSION"))));

    let build_help = success(&["build", "--mascotte", "--help"]);
    assert!(build_help.contains("_ooOoo_"));
    assert!(build_help.contains("Usage: elephc build"));
}

/// When information flags are combined, the fixed precedence is version, capabilities, help.
#[test]
fn information_flag_precedence_is_pinned() {
    let version = format!("elephc {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(success(&["--help", "--version"]), version);
    assert_eq!(success(&["--version", "--help"]), version);
    assert_eq!(success(&["build", "--help", "--version"]), version);

    let report = success(&["--print-capabilities"]);
    assert_eq!(success(&["--help", "--print-capabilities"]), report);
}

/// `--print-capabilities` wins in any position and keeps its TSV contract.
#[test]
fn capabilities_are_global_and_machine_readable() {
    let report = success(&["--print-capabilities"]);
    assert!(!report.is_empty(), "the capability report is empty");
    for line in report.lines() {
        assert!(
            line.starts_with("bridge\t") || line.starts_with("capability\t"),
            "unexpected capability line: {line:?}"
        );
        assert!(line.split('\t').count() >= 2, "malformed line: {line:?}");
    }
    assert!(report.contains("monitoring"));
    assert!(report.contains("pdo"));
    assert!(report.contains("regex"));
    assert_eq!(success(&["native", "--print-capabilities"]), report);
    assert_eq!(success(&["build", "--print-capabilities", "app.php"]), report);
    assert_eq!(success(&["help", "--print-capabilities"]), report);
    assert_eq!(success(&["build", "--print-capabilities", "a.php", "b.php"]), report);
    assert_eq!(success(&["capabilities"]), report);
}

/// Every command help topic prints a reference and matches its `--help` flag.
#[test]
fn help_topics_render_references() {
    let cases: &[(&[&str], &str, &str)] = &[
        (&["help", "build"], "Usage: elephc build", "--emit"),
        (&["help", "run"], "Usage: elephc run", "-- <program-args>"),
        (&["help", "scan"], "Usage: elephc scan", "--json"),
        (&["help", "native"], "Usage:", "native add"),
        (&["help", "extension"], "Usage:", "extension add"),
        (&["help", "repl"], "Usage: elephc repl", "interactive PHP"),
        (&["help", "test"], "Usage: elephc test", "--filter"),
        (&["help", "monitor"], "Usage: elephc monitor", "--apm"),
        (&["help", "apm"], "Usage: elephc apm", "monitor --apm"),
        (&["help", "trace"], "Usage: elephc trace stitch", "monitor --stitch"),
        (&["help", "capabilities"], "Usage: elephc capabilities", "--print-capabilities"),
        (&["help", "doctor"], "Usage: elephc doctor", "toolchain"),
        (&["help", "init"], "Usage: elephc init", "--force"),
        (&["help", "bridges"], "Usage: elephc bridges fetch", "ELEPHC_BRIDGE_CACHE"),
    ];
    for &(args, first, needle) in cases {
        let text = success(args);
        assert!(text.starts_with(first), "{} starts with {first:?}? {text:?}", args.join(" "));
        assert!(text.contains(needle), "{} is missing {needle:?}", args.join(" "));
    }
    assert_eq!(success(&["help", "build"]), success(&["build", "--help"]));
    assert_eq!(success(&["help", "scan"]), success(&["scan", "--help"]));
    assert_eq!(success(&["help", "native"]), success(&["native", "--help"]));
    assert_eq!(success(&["help", "extension"]), success(&["extension", "--help"]));
    assert_eq!(success(&["help", "repl"]), success(&["repl", "--help"]));
    assert_eq!(success(&["help", "test"]), success(&["test", "--help"]));
    assert_eq!(success(&["help", "monitor"]), success(&["monitor", "--help"]));
    assert_eq!(success(&["help", "run"]), success(&["run", "--help"]));
    assert_eq!(success(&["help", "apm"]), success(&["apm", "--help"]));
    assert_eq!(success(&["help", "trace"]), success(&["trace", "--help"]));
    assert_eq!(
        success(&["help", "capabilities"]),
        success(&["capabilities", "--help"])
    );
    assert_eq!(success(&["help", "doctor"]), success(&["doctor", "--help"]));
    assert_eq!(success(&["help", "init"]), success(&["init", "--help"]));
    assert_eq!(success(&["help", "bridges"]), success(&["bridges", "--help"]));
}

/// Every command accepts both `--help` and `-h`, and both render the same reference.
#[test]
fn short_and_long_help_flags_match_on_every_command() {
    let cases: &[(&[&str], &[&str])] = &[
        (&["build", "-h"], &["build", "--help"]),
        (&["run", "-h"], &["run", "--help"]),
        (&["scan", "-h"], &["scan", "--help"]),
        (&["native", "-h"], &["native", "--help"]),
        (&["native", "add", "-h"], &["native", "add", "--help"]),
        (&["native", "install", "-h"], &["native", "install", "--help"]),
        (&["native", "remove", "-h"], &["native", "remove", "--help"]),
        (&["native", "list", "-h"], &["native", "list", "--help"]),
        (&["native", "doctor", "-h"], &["native", "doctor", "--help"]),
        (&["native", "prune", "-h"], &["native", "prune", "--help"]),
        (&["extension", "-h"], &["extension", "--help"]),
        (&["extension", "add", "-h"], &["extension", "add", "--help"]),
        (&["extension", "install", "-h"], &["extension", "install", "--help"]),
        (&["extension", "remove", "-h"], &["extension", "remove", "--help"]),
        (&["extension", "list", "-h"], &["extension", "list", "--help"]),
        (&["repl", "-h"], &["repl", "--help"]),
        (&["test", "-h"], &["test", "--help"]),
        (&["monitor", "-h"], &["monitor", "--help"]),
        (&["apm", "-h"], &["apm", "--help"]),
        (&["trace", "-h"], &["trace", "--help"]),
        (&["capabilities", "-h"], &["capabilities", "--help"]),
        (&["doctor", "-h"], &["doctor", "--help"]),
        (&["init", "-h"], &["init", "--help"]),
        (&["bridges", "-h"], &["bridges", "--help"]),
        (&["bridges", "fetch", "-h"], &["bridges", "fetch", "--help"]),
    ];
    for &(short, long) in cases {
        assert_eq!(
            success(short),
            success(long),
            "{short:?} and {long:?} must render the same help"
        );
    }
}

/// `help` accepts the future `--all` flag and rejects other trailing tokens.
#[test]
fn help_accepts_all_and_rejects_other_trailing_tokens() {
    let default = success(&["help", "build"]);
    let all = success(&["help", "build", "--all"]);
    assert_ne!(all, default);
    assert!(all.contains("Advanced:"), "advanced help is missing its appendix");
    assert!(!default.contains("Advanced:"));
    assert_eq!(all, success(&["build", "--help", "--all"]));
    let monitor_all = success(&["help", "monitor", "--all"]);
    assert!(monitor_all.contains("Advanced:"));
    assert_ne!(monitor_all, success(&["help", "monitor"]));
    let global_all = success(&["help", "--all"]);
    assert!(global_all.contains("Advanced:"));
    assert_ne!(global_all, success(&["help"]));
    assert_eq!(success(&["--help", "--all"]), global_all);
    assert_eq!(success(&["help", "--all", "-h"]), global_all);
    assert!(success(&["run", "--help", "--all"]).contains("Advanced:"));
    assert_eq!(success(&["help", "build", "--help"]), default);
    assert_eq!(success(&["help", "build", "-h"]), default);
    usage_error(
        &["help", "build", "nonsense"],
        "`elephc help` takes one command name",
    );
}

/// An unknown help topic is a usage error naming the topic.
#[test]
fn unknown_help_topic_is_rejected() {
    usage_error(&["help", "nope"], "Unknown help topic 'nope'");
    usage_error(&["help", "--"], "Unknown help topic '--'");
}

/// Every help surface ends with exactly one newline.
#[test]
fn help_outputs_end_with_exactly_one_newline() {
    let cases: &[&[&str]] = &[
        &[],
        &["--help"],
        &["-h"],
        &["help"],
        &["help", "--help"],
        &["help", "build"],
        &["build", "--help"],
        &["build", "-h"],
        &["help", "scan"],
        &["scan", "--help"],
        &["scan", "-h"],
        &["help", "native"],
        &["native", "--help"],
        &["native", "-h"],
        &["help", "extension"],
        &["extension", "--help"],
        &["extension", "-h"],
        &["help", "repl"],
        &["repl", "--help"],
        &["repl", "-h"],
        &["help", "test"],
        &["test", "--help"],
        &["test", "-h"],
        &["help", "monitor"],
        &["monitor", "--help"],
        &["monitor", "-h"],
        &["run", "--help"],
        &["run", "-h"],
        &["apm", "--help"],
        &["trace", "--help"],
        &["capabilities", "--help"],
        &["doctor", "--help"],
        &["init", "--help"],
        &["help", "run", "--all"],
        &["help", "build", "--all"],
        &["run", "--help", "--all"],
    ];
    for &args in cases {
        let text = success(args);
        assert!(text.ends_with('\n'), "{args:?} does not end with a newline: {text:?}");
        assert!(
            !text.ends_with("\n\n"),
            "{args:?} ends with a blank line: {text:?}"
        );
    }
}

/// Unknown commands and pre-`build` invocations are guided instead of merely refused.
#[test]
fn unknown_commands_and_legacy_forms_are_guided() {
    usage_error(&["frobnicate"], "Unknown command: frobnicate");
    usage_error(&["app.php"], "did you mean `elephc build app.php`");
    usage_error(
        &["--check", "my app.php"],
        "did you mean `elephc build --check 'my app.php'`",
    );
}

/// Usage errors point at the help surface that can actually solve them.
#[test]
fn usage_errors_point_at_the_right_help() {
    let unknown = run(&["frobnicate"]);
    assert_eq!(unknown.status.code(), Some(1));
    assert!(stderr(&unknown).contains("Run 'elephc --help' to list commands."));

    let build = run(&["build", "--bogus", "app.php"]);
    assert_eq!(build.status.code(), Some(1));
    assert!(stderr(&build).contains("Run 'elephc build --help' for more information."));
}

/// `--help` after an unknown command still prints the command summary.
#[test]
fn help_after_an_unknown_command_prints_the_summary() {
    assert_eq!(success(&["frobnicate", "--help"]), success(&[]));
}

/// `build --help` is command-scoped and never dumps the global command list.
#[test]
fn build_help_is_command_scoped() {
    let help = success(&["build", "--help"]);
    assert!(help.starts_with("Usage: elephc build"));
    for needle in [
        "--emit",
        "--web",
        "--target",
        "--with CAP[,CAP...]",
        "--with-NAME",
        "--with-monitoring=NAMES",
        "--instrument",
        "--instrument=NAMES",
        "--apm",
        "name `{main}` for the top-level root",
        "--keep-symbols",
        "--timings",
        "--color WHEN",
        "--ascii",
    ] {
        assert!(help.contains(needle), "build help is missing {needle:?}");
    }
    assert!(
        !help.contains("Commands:"),
        "build help must not fall back to the global command list"
    );
    let scan_help = success(&["scan", "--help"]);
    assert!(scan_help.starts_with("Usage: elephc scan"), "{scan_help:?}");
    assert!(scan_help.contains("--fail-on"), "{scan_help:?}");
}

/// `build` and `scan` require exactly one source file.
#[test]
fn build_requires_exactly_one_source() {
    usage_error(&["build"], "no source file given");
    usage_error(&["scan"], "no source file given");
    usage_error(&["build", "a.php", "b.php"], "exactly one source file");
    usage_error(&["build", "a.php", "b.php", "c.php"], "exactly one source file");
    usage_error(&["scan", "a.php", "b.php"], "exactly one source file");
}

/// `--with-ffi` is accepted end to end and reaches source validation unchanged.
#[test]
fn with_ffi_is_accepted_before_source_validation() {
    let output = run(&["build", "--with-ffi", "missing-ffi-source-for-cli-test.php"]);
    assert_eq!(output.status.code(), Some(1));
    let err = stderr(&output);
    assert!(err.contains("Error reading"), "{err}");
    assert!(!err.contains("Unknown capability"), "{err}");
}

/// Unknown long and short flags are rejected, not treated as source files.
#[test]
fn unknown_build_flags_are_rejected() {
    usage_error(&["build", "--bogus", "app.php"], "Unknown flag: --bogus");
    usage_error(&["build", "-Z", "app.php"], "Unknown flag: -Z");
}

/// Invalid values name the offending flag and value.
#[test]
fn invalid_build_values_are_rejected() {
    let cases: &[(&[&str], &str)] = &[
        (&["build", "--target", "nope", "app.php"], "unsupported target 'nope'"),
        (&["build", "--target=nope", "app.php"], "unsupported target 'nope'"),
        (&["build", "--php-version", "7.4", "app.php"], "Unsupported PHP version '7.4'"),
        (&["build", "--emit", "nope", "app.php"], "Invalid --emit kind 'nope'"),
        (&["build", "--emit=nope", "app.php"], "Invalid --emit kind 'nope'"),
        (&["build", "--with-nope", "app.php"], "Unknown capability 'nope'"),
        (&["build", "--with", "pdo,nope", "app.php"], "Unknown capability 'nope'"),
        (&["build", "--with"], "Missing capability after --with"),
        (&["build", "--with", "--pdo", "app.php"], "Missing capability after --with"),
        (&["build", "--with=", "app.php"], "non-empty capability name"),
        (&["build", "--output=--app", "app.php"], "Missing path after --output"),
        (&["build", "--heap-size=abc", "app.php"], "Invalid --heap-size"),
        (&["build", "--heap-size", "1", "app.php"], "Invalid --heap-size"),
        (&["build", "--null-repr=nope", "app.php"], "Unknown null representation: nope"),
        (&["build", "--null-repr", "nope", "app.php"], "Unknown null representation: nope"),
        (&["build", "--regalloc=nope", "app.php"], "Unknown register allocator: nope"),
        (&["build", "--ir-opt=nope", "app.php"], "Unknown --ir-opt value: nope"),
        (&["build", "--web", "--web-isolation=nope", "app.php"], "Unknown --web-isolation value: nope"),
        (&["build", "--web", "--web-lifecycle=nope", "app.php"], "Unknown --web-lifecycle value"),
        (&["build", "--apm-collector", "nope", "app.php"], "--apm-collector nope: expected HOST:PORT"),
        (&["build", "--apm-transaction", "nope!", "app.php"], "expected Class::method or a function name"),
        (&["build", "--define", "", "app.php"], "Invalid --define: symbol cannot be empty"),
        (&["build", "--define=--strict-php", "app.php"], "Invalid --define: symbol cannot start with '-'"),
        (&["build", "--ini", "nope", "app.php"], "Invalid --ini 'nope': expected KEY=VALUE"),
        (&["build", "--export-constant", "", "app.php"], "--export-constant requires a constant name"),
        (&["build", "--export-constant", "--emit", "app.php"], "--export-constant requires a constant name"),
        (&["build", "--export-constant=--FOO", "app.php"], "--export-constant requires a constant name"),
        (&["build", "-o"], "Missing path after -o"),
        (&["build", "--output"], "Missing path after --output"),
        (&["build", "--output=", "app.php"], "Missing path after --output"),
        (&["build", "--with-monitoring=", "app.php"], "--with-monitoring=<names> needs at least one function name"),
        (&["build", "--with-monitoring=@/nope/missing", "app.php"], "--with-monitoring=@/nope/missing:"),
    ];
    for &(args, needle) in cases {
        usage_error(args, needle);
    }
}

/// Missing values are reported before any file is read.
#[test]
fn missing_build_values_are_rejected() {
    let cases: &[(&[&str], &str)] = &[
        (&["build", "--target"], "Missing target after --target"),
        (&["build", "--php-version"], "Missing version after --php-version"),
        (&["build", "--emit"], "Missing emit kind after --emit"),
        (&["build", "--export-constant"], "--export-constant requires a constant name"),
        (&["build", "--define"], "Missing symbol after --define"),
        (&["build", "-D"], "Missing symbol after -D"),
        (&["build", "--ini"], "Missing key=value after --ini"),
        (&["build", "--link"], "Missing library name after --link"),
        (&["build", "-l"], "Missing library name after -l"),
        (&["build", "--link-path"], "Missing path after --link-path"),
        (&["build", "-L"], "Missing path after -L"),
        (&["build", "--framework"], "Missing framework name after --framework"),
        (&["build", "--web-isolation"], "Missing mode after --web-isolation"),
        (&["build", "--web-lifecycle"], "Missing mode after --web-lifecycle"),
        (&["build", "--apm-collector"], "--apm-collector : expected HOST:PORT"),
        (&["build", "--apm-transaction"], "--apm-transaction : expected Class::method or a function name"),
        (&["build", "--heap-size"], "Missing bytes after --heap-size"),
        (&["build", "--null-repr"], "Missing mode after --null-repr"),
        (&["build", "--regalloc"], "Missing mode after --regalloc"),
        (&["build", "--ir-opt"], "Missing mode after --ir-opt"),
    ];
    for &(args, needle) in cases {
        usage_error(args, needle);
    }
}

/// Mutually exclusive modes and mode-specific flags are refused with a focused message.
#[test]
fn conflicting_build_modes_are_rejected() {
    let cases: &[(&[&str], &str)] = &[
        (&["build", "--emit-ir", "--emit-asm", "app.php"], "mutually exclusive"),
        (&["build", "--emit", "ir", "--emit-asm", "app.php"], "mutually exclusive"),
        (&["build", "--emit=asm", "--check", "app.php"], "mutually exclusive"),
        (&["build", "--check", "--emit-ir", "app.php"], "mutually exclusive"),
        (&["build", "--check", "--emit-asm", "app.php"], "mutually exclusive"),
        (&["build", "-o", "out", "--check", "app.php"], "-o/--output is only supported"),
        (&["build", "--output=out", "--emit", "ir", "app.php"], "-o/--output is only supported"),
        (&["build", "-o", "out", "--emit-asm", "app.php"], "-o/--output is only supported"),
        (&["build", "--web", "--check", "app.php"], "--web cannot be combined with --check"),
        (&["build", "--web", "--emit", "cdylib", "app.php"], "library --emit kind"),
        (&["build", "--web", "--emit", "staticlib", "app.php"], "library --emit kind"),
        (&["build", "--web", "--emit", "phpext", "app.php"], "library --emit kind"),
        (&["build", "--web", "--emit-asm", "app.php"], "--web cannot be combined with --emit-asm"),
        (&["build", "--web", "--emit-ir", "app.php"], "--web cannot be combined with --emit-ir"),
        (&["build", "--web-isolation=pool", "app.php"], "--web-isolation requires --web"),
        (&["build", "--web-lifecycle=application", "app.php"], "--web-lifecycle requires --web"),
        (&["build", "--web", "--web-isolation=pool", "--web-lifecycle=application", "app.php"], "requires --web-isolation=worker"),
        (&["build", "--export-constant", "FOO", "app.php"], "--export-constant requires --emit phpext"),
        (&["build", "--emit", "phpext", "--with-apm", "app.php"], "transaction monitoring (--apm) cannot be combined with --emit phpext"),
        (&["build", "--emit", "cdylib", "--with-monitoring", "app.php"], "instrumentation (--instrument) cannot be combined with a library --emit kind"),
        (&["build", "--target", "ios-arm64", "app.php"], "iOS targets do not emit standalone executables"),
    ];
    for &(args, needle) in cases {
        usage_error(args, needle);
    }
}

/// `--define` does not swallow the following flag as a symbol.
#[test]
fn define_does_not_swallow_the_next_flag() {
    usage_error(
        &["build", "--define", "--strict-php", "app.php"],
        "Missing symbol after --define",
    );
}

/// Every command family exposes help without touching a project or a program.
#[test]
fn subcommand_help_is_available() {
    let cases: &[(&[&str], &str)] = &[
        (&["native", "--help"], "elephc native add"),
        (&["native", "help"], "elephc native add"),
        (&["native", "-h"], "elephc native add"),
        (&["native", "install", "-h"], "elephc native install"),
        (&["extension", "--help"], "elephc extension add"),
        (&["extension", "help"], "elephc extension add"),
        (&["repl", "--help"], "elephc repl"),
        (&["test", "--help"], "elephc test"),
        (&["monitor", "--help"], "elephc monitor"),
        (&["run", "--help"], "elephc run"),
        (&["apm", "--help"], "elephc apm"),
        (&["trace", "--help"], "elephc trace stitch"),
    ];
    for &(args, needle) in cases {
        let text = success(args);
        assert!(text.contains(needle), "{} is missing {needle:?}", args.join(" "));
    }
}

/// Every help screen indents its option rows so the shared renderer can style them.
#[test]
fn help_screens_indent_option_rows() {
    let topics = [
        "build",
        "scan",
        "run",
        "test",
        "repl",
        "monitor",
        "apm",
        "trace",
        "native",
        "extension",
        "capabilities",
        "doctor",
        "init",
        "bridges",
    ];
    for topic in topics {
        let text = success(&["help", topic]);
        for line in text.lines() {
            // Option rows carry an aligned description, i.e. two or more spaces after the
            // flag token. Prose paragraphs also start with flags in this help, but with one
            // space between words; a comma marks a flag list, not a row.
            let Some(space) = line.find(char::is_whitespace) else {
                continue;
            };
            let token = &line[..space];
            if token.starts_with("--")
                && !token.ends_with(',')
                && line[space..].starts_with("  ")
            {
                assert!(
                    line.starts_with("  "),
                    "{topic}: option row is not indented: {line:?}"
                );
            }
        }
    }
}

/// `-o` cannot replace the source file or one of the intermediates written beside it.
#[test]
fn output_cannot_overwrite_the_source_or_intermediates() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-collide-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("main.php");
    std::fs::write(&source, "<?php echo 1;\n").expect("write fixture");
    let source_arg = source.to_str().expect("utf-8 temp path");

    for (output, needle) in [
        ("main.php", "source file"),
        ("main.o", "both the object and the binary"),
        ("main.s", "both the assembly and the binary"),
    ] {
        let output_path = dir.join(output);
        let output_arg = output_path.to_str().expect("utf-8 temp path");
        let result = run(&["build", "-o", output_arg, source_arg]);
        assert_eq!(
            result.status.code(),
            Some(1),
            "`-o {output}` should be refused: {}",
            stderr(&result)
        );
        assert!(
            stderr(&result).contains(needle),
            "`-o {output}` stderr\n{}\ndoes not contain {needle:?}",
            stderr(&result)
        );
        assert_eq!(
            std::fs::read_to_string(&source).expect("source must survive"),
            "<?php echo 1;\n",
            "`-o {output}` changed the source file"
        );
    }

    std::fs::remove_dir_all(&dir).ok();
}

/// The monitoring spellings reach the shared build parser end-to-end.
#[test]
fn monitoring_flags_are_accepted_by_build_and_refused_by_scan() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-monitor-flags-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("main.php");
    std::fs::write(&source, "<?php\necho 1;\n").expect("write fixture");
    let source = source.to_str().expect("utf-8 temp path");

    for flag in ["--instrument", "--apm"] {
        let built = run(&["build", flag, source]);
        assert!(built.status.success(), "`{flag}` failed: {}", stderr(&built));
        let scanned = run(&["scan", flag, source]);
        assert!(!scanned.status.success(), "scan must refuse `{flag}`");
        assert!(
            stderr(&scanned).contains("takes no artifact options"),
            "`{flag}` refusal names the contract: {}",
            stderr(&scanned)
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// Scan refuses build-only inspection/profiling flags instead of silently ignoring them.
#[test]
fn scan_refuses_inert_inspection_flags() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-scan-inert-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("main.php");
    std::fs::write(&source, "<?php\necho 1;\n").expect("write fixture");
    let source = source.to_str().expect("utf-8 temp path");

    for flag in [
        "--timings",
        "--report-generics",
        "--heap-debug",
        "--web-isolation=worker",
        "--web-lifecycle=request",
    ] {
        let scanned = run(&["scan", flag, source]);
        assert!(!scanned.status.success(), "scan must refuse `{flag}`");
        assert!(
            stderr(&scanned).contains("takes no artifact options"),
            "`{flag}` refusal names the contract: {}",
            stderr(&scanned)
        );
    }
    // The application+pool combination must reach the scan refusal, not the
    // build-only consistency check.
    let combined = run(&[
        "scan",
        "--web-isolation=pool",
        "--web-lifecycle=application",
        source,
    ]);
    assert!(!combined.status.success());
    assert!(
        stderr(&combined).contains("takes no artifact options"),
        "the scan contract must win: {}",
        stderr(&combined)
    );
    std::fs::remove_dir_all(&dir).ok();
}

/// Report destinations are validated against the entry, the file closure and each
/// other; a bad path must never truncate a source or silently overwrite the other report.
#[test]
fn scan_refuses_report_destinations_that_collide() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-scan-paths-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("app.php");
    let include = dir.join("inc.php");
    let report = dir.join("report.json");
    std::fs::write(&source, "<?php\nrequire __DIR__ . '/inc.php';\necho helper();\n").expect("write source");
    std::fs::write(&include, "<?php\nfunction helper(): int { return 1; }\n").expect("write include");
    let source_s = source.to_str().expect("utf-8 source");
    let include_s = include.to_str().expect("utf-8 include");
    let report_s = report.to_str().expect("utf-8 report");
    let source_text = std::fs::read_to_string(&source).expect("read source");
    let include_text = std::fs::read_to_string(&include).expect("read include");

    let entry = run(&["scan", source_s, "--json", source_s]);
    assert!(!entry.status.success());
    assert!(stderr(&entry).contains("overwrite a source file"), "{}", stderr(&entry));
    assert_eq!(std::fs::read_to_string(&source).expect("source survives"), source_text);

    let include_hit = run(&["scan", source_s, "--json", include_s]);
    assert!(!include_hit.status.success());
    assert!(stderr(&include_hit).contains("overwrite a source file"), "{}", stderr(&include_hit));
    assert_eq!(std::fs::read_to_string(&include).expect("include survives"), include_text);

    let same = run(&["scan", source_s, "--json", report_s, "--html", report_s]);
    assert!(!same.status.success());
    assert!(stderr(&same).contains("different paths"), "{}", stderr(&same));

    let empty = run(&["scan", source_s, "--json="]);
    assert!(!empty.status.success());
    assert!(stderr(&empty).contains("needs a file path"), "{}", stderr(&empty));

    let swallowed = run(&["scan", source_s, "--json", "--fail-on=advisory"]);
    assert!(!swallowed.status.success());
    assert!(stderr(&swallowed).contains("needs a file path"), "{}", stderr(&swallowed));

    for (option, file) in [
        ("--json=-V", "-V"),
        ("--html=-V", "-V"),
        ("--json=-DFOO", "-DFOO"),
        ("--html=-lfoo", "-lfoo"),
        ("--json=-oout", "-oout"),
        ("--html=-Ldir", "-Ldir"),
        ("--json=-qz", "-qz"),
    ] {
        let rejected = elephc()
            .current_dir(&dir)
            .args(["scan", source_s, option])
            .output()
            .expect("spawn elephc");
        assert!(!rejected.status.success(), "{option} must be rejected");
        assert!(
            stderr(&rejected).contains("needs a file path"),
            "{option}: {}",
            stderr(&rejected)
        );
        assert!(
            !dir.join(file).exists(),
            "{option} must not write a {file} report"
        );
    }
    let allowed_dash_filename = elephc()
        .current_dir(&dir)
        .args(["scan", source_s, "--json=-report.json"])
        .output()
        .expect("spawn elephc");
    assert!(
        allowed_dash_filename.status.success(),
        "{}",
        stderr(&allowed_dash_filename)
    );
    assert!(
        dir.join("-report.json").exists(),
        "a dash-prefixed filename whose prefix is not a known short option stays valid"
    );
    let version = run(&["scan", source_s, "--json", "-V"]);
    assert!(version.status.success(), "{}", stderr(&version));
    assert!(stdout(&version).contains("elephc "), "{}", stdout(&version));
    assert!(!dir.join("-V").exists(), "global -V must not write a report");

    std::fs::remove_dir_all(&dir).ok();
}

/// `build --emit ir` prints the module and writes no artifact beside the source.
#[test]
fn emit_ir_prints_without_artifacts() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-eir-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("main.php");
    std::fs::write(&source, "<?php\necho 1;\n").expect("write fixture");

    let output = run(&[
        "build",
        "--emit",
        "ir",
        source.to_str().expect("utf-8 temp path"),
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("module target="),
        "missing EIR text: {}",
        stdout(&output)
    );
    for artifact in ["main", "main.o", "main.s"] {
        assert!(
            !dir.join(artifact).exists(),
            "`--emit ir` wrote {artifact} beside the source"
        );
    }
    std::fs::remove_dir_all(&dir).ok();
}

/// `init` creates missing parent directories for an explicit manifest path.
#[test]
fn init_creates_nested_parent_directories() {
    let dir =
        std::env::temp_dir().join(format!("elephc-cli-init-nested-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let manifest = dir.join("nested/deeper/elephc.toml");
    let output = run(&["init", manifest.to_str().expect("utf-8 temp path")]);
    assert!(output.status.success(), "{}", stderr(&output));
    let text = std::fs::read_to_string(&manifest).expect("manifest must exist");
    assert!(text.contains("[ini]"), "unexpected manifest: {text}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A piped `--timings` report keeps the historical plain three-column ASCII table.
#[test]
fn piped_timings_keep_the_plain_table() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-timings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("ok.php");
    std::fs::write(&source, "<?php\necho 1;\n").expect("write fixture");
    let output = run(&[
        "build",
        "--check",
        "--timings",
        source.to_str().expect("utf-8 temp path"),
    ]);
    assert!(output.status.success(), "{}", stderr(&output));
    let err = stderr(&output);
    assert!(err.contains("Compiler timings"), "{err}");
    assert!(err.contains("| Phase"), "{err}");
    assert!(err.contains("100.0%"), "{err}");
    assert!(err.contains("+---"), "plain tables use ASCII borders: {err}");
    assert!(!err.contains('\u{2588}'), "piped runs draw no bars: {err}");
    assert!(!err.contains("\u{1b}["), "piped runs carry no ANSI: {err}");
    std::fs::remove_dir_all(&dir).ok();
}

/// `--color=never` on a terminal keeps the source context; only the ANSI escapes go away.
#[cfg(unix)]
#[test]
fn terminal_diagnostics_keep_context_without_color() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-pty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("broken.php");
    std::fs::write(&source, "<?php\necho ;\n").expect("write fixture");
    let output = run_in_pty(&[
        "scan",
        "--quiet",
        "--color=never",
        source.to_str().expect("utf-8 temp path"),
    ]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "pty analysis failed to run: {}",
        stderr(&output)
    );
    let mut text = stdout(&output);
    text.push_str(&stderr(&output));
    assert!(
        text.contains('\u{2502}') && text.contains('^'),
        "a terminal diagnostic lost its source snippet: {text}"
    );
    assert!(text.contains("help:"), "a terminal diagnostic lost its help line: {text}");
    assert!(!text.contains('\u{1b}'), "`--color=never` emitted ANSI: {text}");
    std::fs::remove_dir_all(&dir).ok();
}

/// A piped failure keeps the historical one-line diagnostic: no snippet, caret or help line.
#[test]
fn plain_failures_do_not_add_a_source_snippet() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-plain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("broken.php");
    std::fs::write(&source, "<?php\necho ;\n").expect("write fixture");
    let output = run(&["scan", source.to_str().expect("utf-8 temp path")]);
    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    let err = stderr(&output);
    assert!(err.contains("Unexpected token"), "{err}");
    assert!(!err.contains('\u{2502}'), "piped diagnostics must stay plain: {err}");
    assert!(!err.contains("help:"), "piped diagnostics must stay plain: {err}");
    assert!(!err.contains("\u{1b}["), "piped diagnostics must carry no ANSI: {err}");
    std::fs::remove_dir_all(&dir).ok();
}

/// Subcommand usage errors are routed to stderr with exit code 1.
#[test]
fn subcommand_usage_errors_are_rejected() {
    let cases: &[(&[&str], &str)] = &[
        (&["native"], "missing native command"),
        (&["native", "nonsense"], "unknown native command 'nonsense'"),
        (&["native", "install", "--offline", "--offline"], "may be specified only once"),
        (&["extension"], "missing extension command"),
        (&["extension", "nonsense"], "unknown extension command 'nonsense'"),
        (&["test", "a", "b"], "one test path"),
        (&["test", "--emit-ir"], "is not accepted by `elephc test`"),
        (&["repl", "--target=ios-arm64"], "unrecognized REPL option"),
        (&["monitor"], "no program given"),
        (&["monitor", "--duration", "nope", "app"], "invalid --duration 'nope'"),
        (&["monitor", "--bogus", "app"], "unknown monitor option '--bogus'"),
        (&["monitor", "--serve", "127.0.0.1:9000", "app"], "--serve requires --live and --html"),
        (&["monitor", "--exact", "--out", "x", "app"], "--exact cannot be combined with --out"),
        (&["monitor", "--apm"], "--apm needs a running service"),
        (&["monitor", "--store", "dir", "app"], "only applies to --apm"),
        (&["monitor", "--", "--version"], "no program given"),
        (&["monitor", "--", "--print-capabilities"], "no program given"),
        (&["test", "--filter"], "missing pattern after --filter"),
        (&["test", "--timeout", "abc"], "non-negative number of seconds"),
        (&["apm"], "--apm needs a running service"),
        (&["run", "--check", "app.php"], "needs an executable"),
        (&["run", "--emit", "cdylib", "app.php"], "needs an executable"),
        (&["run", "--emit", "ir", "app.php"], "needs an executable"),
        (&["run", "--emit-asm", "app.php"], "needs an executable"),
        (&["run", "--web", "app.php"], "cannot launch a web server"),
        (&["run", "--bogus", "app.php"], "Run 'elephc run --help'"),
        (&["run"], "no source file given"),
        (&["trace"], "requires the `stitch` subcommand"),
        (&["trace", "stitch"], "needs at least one log file"),
        (&["trace", "stitch", "--bogus", "a.log"], "unknown trace option"),
        (&["trace", "stitch", "--", "a.log"], "unknown trace option"),
        (&["trace", "stitch", "--html", "--otlp", "a.log"], "needs a value"),
        (&["capabilities", "extra"], "takes no arguments"),
        (&["capabilities", "-q"], "takes no arguments"),
        (&["doctor", "extra"], "takes no arguments"),
        (&["doctor", "--quiet"], "takes no arguments"),
        (&["init", "a", "b"], "one optional path"),
        (&["bridges"], "needs a command"),
        (&["bridges", "unpack"], "unknown bridges command"),
        (&["bridges", "fetch", "--bogus"], "unknown bridges option"),
        (&["bridges", "fetch", "--target", "mars-z80"], "mars-z80"),
        (&["bridges", "prune", "extra"], "takes no arguments"),
        (&["bridges", "pack", "--target", "linux-x86_64"], "needs --archives"),
        (&["bridges", "index", "--out", "dist"], "at least one bundle"),
    ];
    for &(args, needle) in cases {
        usage_error(args, needle);
    }
}

/// `bridges path` exits 1 with the fetch command as recovery when the bundle is not installed,
/// and `bridges prune` on an empty cache removes nothing; both use `ELEPHC_BRIDGE_CACHE`.
#[test]
fn bridges_commands_report_an_empty_cache() {
    let cache = std::env::temp_dir().join(format!("elephc_cli_bridges_{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&cache);
    let path = elephc()
        .args(["bridges", "path", "--target", "ios-arm64"])
        .env("ELEPHC_BRIDGE_CACHE", &cache)
        .output()
        .expect("spawn elephc");
    assert_eq!(path.status.code(), Some(1));
    assert!(stdout(&path).is_empty());
    assert!(stderr(&path).contains("recovery: elephc bridges fetch --target ios-arm64"), "{}", stderr(&path));
    let prune = elephc()
        .args(["bridges", "prune"])
        .env("ELEPHC_BRIDGE_CACHE", &cache)
        .output()
        .expect("spawn elephc");
    assert_eq!(prune.status.code(), Some(0), "{}", stderr(&prune));
    assert!(stdout(&prune).is_empty());
    let offline = elephc()
        .args(["bridges", "fetch", "--target", "ios-arm64"])
        .env("ELEPHC_BRIDGE_CACHE", &cache)
        .env("ELEPHC_BRIDGE_OFFLINE", "1")
        .output()
        .expect("spawn elephc");
    assert_eq!(offline.status.code(), Some(1));
    assert!(stderr(&offline).contains("downloads are off"), "{}", stderr(&offline));
    let _ = std::fs::remove_dir_all(&cache);
}

/// `bridges list` prints the iOS bundle's archive set, which carries the crypto bridge but
/// not the PDO bridge iOS does not build.
#[test]
fn bridges_list_prints_the_archives_of_a_target() {
    let listed = success(&["bridges", "list", "--target", "ios-arm64"]);
    let names: Vec<&str> = listed.lines().collect();
    assert!(names.contains(&"libelephc_crypto.a"), "{listed}");
    assert!(!names.contains(&"libelephc_pdo.a"), "{listed}");
}

/// A `run` build for another target is refused before any compilation starts.
#[test]
fn run_refuses_a_cross_target_build() {
    let foreign = if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "linux-x86_64"
    } else {
        "macos-aarch64"
    };
    usage_error(&["run", "--target", foreign, "app.php"], "executes on the host");
}

/// Removes leading section markers so tests can compare the undecorated help.
fn strip_leading_markers(text: &str, marker: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            output.push('\n');
        }
        output.push_str(line.strip_prefix(marker).unwrap_or(line));
    }
    output
}

/// Removes ANSI SGR sequences so tests can compare the visible text.
fn strip_ansi(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\u{1b}' {
            if chars.peek() == Some(&'[') {
                chars.next();
            }
            for next in chars.by_ref() {
                if next.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            output.push(ch);
        }
    }
    output
}

/// `--color=always` overrides `NO_COLOR` and colors help without changing its
/// visible text; `--color=never` is an explicit opt-out on every command.
#[test]
fn color_policy_is_global_and_preserves_visible_text() {
    let plain = success(&["build", "--help"]);
    assert!(!plain.contains('\u{1b}'), "captured help should be plain");

    let colored = elephc()
        .args(["build", "--help", "--color=always"])
        .output()
        .expect("spawn elephc");
    assert!(colored.status.success());
    let colored = stdout(&colored);
    assert!(colored.contains('\u{1b}'), "forced color emitted no ANSI");
    let visible = strip_ansi(&colored);
    assert!(visible.starts_with("elephc build"));
    assert!(visible.contains("PHP \u{2192} native"));
    assert!(visible.contains("\u{25b8} Modes:"));
    assert!(strip_leading_markers(&visible, "\u{25b8} ").ends_with(&plain));

    let ascii = elephc()
        .args(["build", "--help", "--color=always", "--ascii"])
        .output()
        .expect("spawn elephc");
    let ascii = strip_ansi(&stdout(&ascii));
    assert!(ascii.contains("PHP -> native"));
    assert!(ascii.contains("> Modes:"));
    assert!(strip_leading_markers(&ascii, "> ").ends_with(&plain));

    assert_eq!(success(&["--color", "never", "build", "--help"]), plain);
    assert!(
        success(&["native", "add", "--help", "--color=always"]).contains('\u{1b}'),
        "a command-scoped help path must honor the global color policy"
    );
}

/// `doctor` prints a usable host report and exits successfully when tools exist.
#[test]
fn doctor_reports_the_host_toolchain() {
    let output = run(&["doctor"]);
    let text = stdout(&output);
    assert!(
        output.status.success(),
        "doctor failed: {}\n{text}",
        stderr(&output)
    );
    for needle in ["elephc doctor", "assembler", "linker", "project manifest"] {
        assert!(text.contains(needle), "doctor output is missing {needle:?}: {text}");
    }
}

/// `init` creates a manifest once, protects it, and overwrites it only with `--force`.
#[test]
fn init_writes_and_protects_the_manifest() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-init-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("create init fixture");

    let first = elephc().current_dir(&dir).args(["init"]).output().expect("spawn init");
    assert!(first.status.success(), "{}", stderr(&first));
    let manifest = dir.join("elephc.toml");
    assert!(manifest.exists());
    assert!(std::fs::read_to_string(&manifest).unwrap().contains("[ini]"));

    let second = elephc().current_dir(&dir).args(["init"]).output().expect("spawn init");
    assert_eq!(second.status.code(), Some(1));
    assert!(stderr(&second).contains("already exists"));

    let forced = elephc()
        .current_dir(&dir)
        .args(["init", "--force"])
        .output()
        .expect("spawn init --force");
    assert!(forced.status.success(), "{}", stderr(&forced));

    let _ = std::fs::remove_dir_all(&dir);
}

/// `--color` rejects values outside `auto|always|never` on every command.
#[test]
fn invalid_color_values_are_usage_errors() {
    usage_error(&["--color", "sometimes"], "invalid --color");
    usage_error(&["build", "--color=sometimes", "app.php"], "invalid --color");
    usage_error(&["build", "--color"], "Missing value after --color");
}

/// `CLICOLOR_FORCE` enables auto color through a pipe, but `NO_COLOR` still wins.
#[test]
fn clicolor_force_is_bounded_by_no_color() {
    let source = std::env::temp_dir().join(format!("elephc-clicolor-{}.php", std::process::id()));
    std::fs::write(&source, "<?php $x = ;").expect("write diagnostic fixture");

    let forced = elephc()
        .env_remove("NO_COLOR")
        .env_remove("TERM")
        .env("CLICOLOR_FORCE", "1")
        .args(["scan"])
        .arg(&source)
        .output()
        .expect("spawn elephc");
    assert!(
        stderr(&forced).contains('\u{1b}'),
        "CLICOLOR_FORCE emitted no ANSI: {}",
        stderr(&forced)
    );

    let no_color = elephc()
        .env("NO_COLOR", "1")
        .env_remove("TERM")
        .env("CLICOLOR_FORCE", "1")
        .args(["scan"])
        .arg(&source)
        .output()
        .expect("spawn elephc");
    assert!(
        !stderr(&no_color).contains('\u{1b}'),
        "NO_COLOR must win over CLICOLOR_FORCE: {}",
        stderr(&no_color)
    );

    let _ = std::fs::remove_file(&source);
}

/// Information flags render even when the presentation flags beside them are malformed.
#[test]
fn information_flags_win_over_a_malformed_color() {
    assert!(success(&["--version", "--color=sometimes"]).starts_with("elephc "));
    assert!(success(&["--help", "--color=sometimes"]).contains("Usage: elephc"));
    assert!(success(&["build", "--help", "--color"]).contains("Usage: elephc build"));
    assert!(success(&["help", "build", "--color=sometimes"]).contains("Usage: elephc build"));
}

/// Compiler diagnostics honor the global color policy even under `--quiet`.
#[test]
fn diagnostics_honor_the_color_policy() {
    let source = std::env::temp_dir().join(format!("elephc-color-{}.php", std::process::id()));
    std::fs::write(&source, "<?php $x = ;").expect("write diagnostic fixture");

    let colored = elephc()
        .args(["scan", "--quiet", "--color=always"])
        .arg(&source)
        .output()
        .expect("spawn elephc");
    assert_eq!(colored.status.code(), Some(1));
    assert!(
        stderr(&colored).contains('\u{1b}'),
        "forced color emitted no ANSI diagnostic: {}",
        stderr(&colored)
    );
    assert!(
        !stderr(&colored).contains('\u{2502}') && !stderr(&colored).contains('^'),
        "a piped diagnostic must not add a source snippet: {}",
        stderr(&colored)
    );
    assert!(
        !stderr(&colored).contains("help:"),
        "a piped diagnostic must not add a contextual help line: {}",
        stderr(&colored)
    );

    let plain = elephc()
        .args(["scan", "--color=never"])
        .arg(&source)
        .output()
        .expect("spawn elephc");
    assert!(
        !stderr(&plain).contains('\u{1b}'),
        "plain diagnostics contained ANSI: {}",
        stderr(&plain)
    );
    assert!(
        !stderr(&plain).contains('\u{2502}') && !stderr(&plain).contains("help:"),
        "a piped diagnostic must stay one line: {}",
        stderr(&plain)
    );

    let ascii = elephc()
        .args(["scan", "--ascii", "--color=always"])
        .arg(&source)
        .output()
        .expect("spawn elephc");
    let ascii = strip_ansi(&stderr(&ascii));
    assert!(ascii.contains("x error"), "ASCII diagnostics need the word-shaped cross: {ascii}");
    assert!(!ascii.contains('\u{2717}'), "ASCII diagnostics used a Unicode cross: {ascii}");

    let _ = std::fs::remove_file(&source);
}

/// `--ascii` is accepted before and after the command without changing help.
#[test]
fn ascii_is_accepted_globally() {
    let plain = success(&["build", "--help"]);
    assert_eq!(success(&["--ascii", "build", "--help"]), plain);
    assert_eq!(success(&["build", "--help", "--ascii"]), plain);
}

/// Help wins over a mode flag, and information flags win over a command.
#[test]
fn help_and_information_flags_win_in_any_position() {
    let build_help = success(&["build", "--help"]);
    assert_eq!(success(&["build", "--check", "--help", "app.php"]), build_help);

    let version = format!("elephc {}\n", env!("CARGO_PKG_VERSION"));
    assert_eq!(success(&["build", "--version", "app.php"]), version);
    assert_eq!(success(&["native", "--version"]), version);

    let report = success(&["--print-capabilities"]);
    assert_eq!(success(&["build", "--print-capabilities", "app.php"]), report);
}

/// The folded `check` token answers with its `scan` migration hint and exits 1.
#[test]
fn check_command_is_folded_into_scan() {
    let output = run(&["check", "app.php"]);
    assert_eq!(output.status.code(), Some(1), "the folded token is refused");
    let err = stderr(&output);
    assert!(err.contains("folded into elephc scan"), "{err}");
    assert!(err.contains("elephc scan [OPTIONS] <source-file>"), "{err}");

    // A help request still wins in any position: the global summary renders.
    let help = run(&["check", "--help"]);
    assert_eq!(help.status.code(), Some(0));
    assert!(stdout(&help).contains("Usage: elephc <COMMAND>"), "{}", stdout(&help));

    // The legacy build flag keeps its analysis path for existing scripts.
    let dir = std::env::temp_dir().join(format!("elephc-cli-folded-check-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("main.php");
    std::fs::write(&source, "<?php\necho 1;\n").expect("write fixture");
    let legacy = run(&[
        "build",
        "--check",
        source.to_str().expect("utf-8 temp path"),
    ]);
    assert!(legacy.status.success(), "{}", stderr(&legacy));
    assert!(stdout(&legacy).contains("Checked"), "{}", stdout(&legacy));
    std::fs::remove_dir_all(&dir).ok();
}

/// `scan` writes its JSON and HTML artifacts from one run and exits by `--fail-on`.
#[test]
fn scan_writes_artifacts_and_exits_by_threshold() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-scan-artifacts-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("main.php");
    std::fs::write(
        &source,
        "<?php\nfunction fetch_page(string $url) { $h = curl_init($url); return curl_exec($h); }\necho fetch_page('https://elephc.dev/');\n",
    )
    .expect("write fixture");
    let source = source.to_str().expect("utf-8 temp path");

    let scanned = run(&[
        "scan",
        source,
        "--json",
        dir.join("report.json").to_str().expect("utf-8"),
        "--html",
        dir.join("report.html").to_str().expect("utf-8"),
    ]);
    assert!(scanned.status.success(), "{}", stderr(&scanned));
    let report = std::fs::read_to_string(dir.join("report.json")).expect("json sidecar");
    assert!(report.contains("\"schema_version\": 1"), "{report:.200}");
    assert!(report.contains("curl"), "the capability finding is in the payload");
    let page = std::fs::read_to_string(dir.join("report.html")).expect("html page");
    assert!(page.starts_with("<!doctype html>"), "{page:.100}");
    assert!(!page.contains("src=\"http"), "the page loads no external script/image");
    assert!(!page.contains("href=\"http"), "the page loads no external stylesheet");

    let advisory = run(&["scan", source, "--fail-on=advisory"]);
    assert_eq!(advisory.status.code(), Some(2), "advisory findings fail the advisory threshold");
    assert!(stdout(&advisory).contains("requires the managed package(s): curl"));
    std::fs::remove_dir_all(&dir).ok();
}


/// A broken include stays a fatal parse error for `build` and the legacy `--check`:
/// only a scan turns it into the unscannable tier.
#[test]
fn broken_include_stays_fatal_outside_scan() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-broken-include-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let main = dir.join("main.php");
    std::fs::write(&main, "<?php\nrequire __DIR__ . '/bad.php';\necho 1;\n").expect("write fixture");
    std::fs::write(dir.join("bad.php"), "<?php function broken() {\n").expect("write include");
    let main = main.to_str().expect("utf-8 temp path");

    for args in [vec!["build", main], vec!["build", "--check", main]] {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(1), "{args:?} must stay fatal: {}", stderr(&output));
        assert!(stderr(&output).contains("Expected '}'"), "{args:?}: {}", stderr(&output));
    }
    // The scan keeps the healthy subgraph and reports the broken file instead.
    let scanned = run(&["scan", main, "--fail-on=advisory"]);
    assert_eq!(scanned.status.code(), Some(2));
    assert!(stdout(&scanned).contains("unscannable"), "{}", stdout(&scanned));
    std::fs::remove_dir_all(&dir).ok();
}

/// Scan-only options are refused when their parsed value equals the default, and
/// `scan --help --all` appends the advanced appendix like every other command.
#[test]
fn scan_option_presence_is_what_counts() {
    usage_error(&["build", "--fail-on=blocking", "app.php"], "are scan options");
    usage_error(&["scan", "--emit", "executable", "app.php"], "takes no artifact options");
    let help = success(&["scan", "--help", "--all"]);
    assert!(help.contains("Usage: elephc scan"), "{help:.200}");
    assert!(help.contains("Advanced:"), "scan --help --all lost its appendix");
}

/// In a terminal, `scan --ascii` uses the word-shaped glyph set and the ASCII mid
/// separator; a piped run stays decoration-free and byte-stable.
#[test]
#[cfg(unix)]
fn scan_ascii_uses_word_glyphs_in_a_terminal() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-scan-ascii-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("main.php");
    std::fs::write(
        &source,
        "<?php\nfunction fetch_page(string $url) { $h = curl_init($url); return curl_exec($h); }\necho fetch_page('https://elephc.dev/');\n",
    )
    .expect("write fixture");
    let source = source.to_str().expect("utf-8 temp path");

    let pty = run_in_pty(&["scan", "--ascii", source]);
    let visible = stdout(&pty);
    assert!(visible.contains("> packages * 1"), "{visible}");
    assert!(visible.contains("- package[") || visible.contains("- package "), "{visible}");

    let piped = run(&["scan", source]);
    let plain = stdout(&piped);
    assert!(!plain.contains('\u{25b8}'), "piped runs carry no markers: {plain}");
    assert!(plain.contains("packages \u{00b7} 1"), "{plain}");
    std::fs::remove_dir_all(&dir).ok();
}
