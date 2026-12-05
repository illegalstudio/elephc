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
        (&["help", "check"], "Usage: elephc build", "--emit"),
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
    ];
    for &(args, first, needle) in cases {
        let text = success(args);
        assert!(text.starts_with(first), "{} starts with {first:?}? {text:?}", args.join(" "));
        assert!(text.contains(needle), "{} is missing {needle:?}", args.join(" "));
    }
    assert_eq!(success(&["help", "build"]), success(&["build", "--help"]));
    assert_eq!(success(&["help", "check"]), success(&["check", "--help"]));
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
}

/// Every command accepts both `--help` and `-h`, and both render the same reference.
#[test]
fn short_and_long_help_flags_match_on_every_command() {
    let cases: &[(&[&str], &[&str])] = &[
        (&["build", "-h"], &["build", "--help"]),
        (&["run", "-h"], &["run", "--help"]),
        (&["check", "-h"], &["check", "--help"]),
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
        &["help", "check"],
        &["check", "--help"],
        &["check", "-h"],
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
    assert_eq!(success(&["check", "--help"]), help);
}

/// `build` and `check` require exactly one source file.
#[test]
fn build_requires_exactly_one_source() {
    usage_error(&["build"], "no source file given");
    usage_error(&["check"], "no source file given");
    usage_error(&["build", "a.php", "b.php"], "exactly one source file");
    usage_error(&["build", "a.php", "b.php", "c.php"], "exactly one source file");
    usage_error(&["check", "a.php", "b.php"], "exactly one source file");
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

/// A piped `--timings` report keeps the historical plain three-column ASCII table.
#[test]
fn piped_timings_keep_the_plain_table() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-timings-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("ok.php");
    std::fs::write(&source, "<?php\necho 1;\n").expect("write fixture");
    let output = run(&[
        "check",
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

/// A piped failure keeps the historical one-line diagnostic: no snippet, caret or help line.
#[test]
fn plain_failures_do_not_add_a_source_snippet() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-plain-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("broken.php");
    std::fs::write(&source, "<?php\necho ;\n").expect("write fixture");
    let output = run(&["check", source.to_str().expect("utf-8 temp path")]);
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
        (&["run", "--web", "app.php"], "cannot launch a web server"),
        (&["run", "--bogus", "app.php"], "Run 'elephc run --help'"),
        (&["run"], "no source file given"),
        (&["trace"], "requires the `stitch` subcommand"),
        (&["trace", "stitch"], "needs at least one log file"),
        (&["trace", "stitch", "--bogus", "a.log"], "unknown trace option"),
        (&["trace", "stitch", "--", "a.log"], "unknown trace option"),
        (&["capabilities", "extra"], "takes no arguments"),
        (&["doctor", "extra"], "takes no arguments"),
        (&["init", "a", "b"], "one optional path"),
    ];
    for &(args, needle) in cases {
        usage_error(args, needle);
    }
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

/// Compiler diagnostics honor the global color policy even under `--quiet`.
#[test]
fn diagnostics_honor_the_color_policy() {
    let source = std::env::temp_dir().join(format!("elephc-color-{}.php", std::process::id()));
    std::fs::write(&source, "<?php $x = ;").expect("write diagnostic fixture");

    let colored = elephc()
        .args(["check", "--quiet", "--color=always"])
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
        stderr(&colored).contains('\u{2502}') && stderr(&colored).contains('^'),
        "forced color emitted no source snippet: {}",
        stderr(&colored)
    );
    assert!(
        stderr(&colored).contains("help:") && stderr(&colored).contains("reported position"),
        "forced color emitted no contextual help line: {}",
        stderr(&colored)
    );

    let plain = elephc()
        .args(["check", "--color=never"])
        .arg(&source)
        .output()
        .expect("spawn elephc");
    assert!(
        !stderr(&plain).contains('\u{1b}'),
        "plain diagnostics contained ANSI: {}",
        stderr(&plain)
    );

    let ascii = elephc()
        .args(["check", "--ascii", "--color=always"])
        .arg(&source)
        .output()
        .expect("spawn elephc");
    let ascii = strip_ansi(&stderr(&ascii));
    assert!(ascii.contains('|'), "ASCII snippet has no gutter: {ascii}");
    assert!(!ascii.contains('\u{2502}'), "ASCII snippet has a Unicode gutter: {ascii}");
    assert!(!ascii.contains('\u{2026}'), "ASCII snippet has a Unicode ellipsis: {ascii}");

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
