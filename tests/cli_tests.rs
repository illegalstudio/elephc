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

use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;
use std::time::{SystemTime, UNIX_EPOCH};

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

/// Returns the throwaway environment root shared by the base command in this test process.
///
/// `ELEPHC_KEY_DIR` must name a directory outside the developer's real `~/.config/elephc`
/// even for a command that never generates a key: a base helper that only unsets it falls
/// back to `$HOME`. `HOME` is redirected for the same reason, because the key-location
/// resolver reads it whenever `ELEPHC_KEY_DIR` is absent. The directory is created once
/// per process and every invocation reuses it, so the helper stays cheap.
fn isolated_environment_root() -> &'static Path {
    static ROOT: OnceLock<PathBuf> = OnceLock::new();
    ROOT.get_or_init(|| {
        let root = std::env::temp_dir().join(format!("elephc-cli-env-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("keys")).expect("create isolated key directory");
        std::fs::create_dir_all(root.join("home")).expect("create isolated home directory");
        root
    })
    .as_path()
}

/// Applies the hermetic environment shared by every command this suite spawns.
///
/// The environment is hermetic by construction: the developer's real attestation key
/// store, signing key, trusted keys and config home can never be reached, whether or not
/// the case is about attestation. Every spawn path (direct execution and the `script`
/// pseudo-terminal wrapper) goes through this function so the two cannot drift.
fn apply_hermetic_environment(command: &mut Command) {
    let root = isolated_environment_root();
    command.env("NO_COLOR", "1");
    command.env("TERM", "dumb");
    command.env_remove("ELEPHC_SIGNING_KEY");
    command.env_remove("ELEPHC_TRUST");
    command.env("ELEPHC_KEY_DIR", root.join("keys"));
    command.env("HOME", root.join("home"));
    command.env_remove("XDG_CONFIG_HOME");
}

/// Returns a command for the `elephc` binary under test with stable decoration.
fn elephc() -> Command {
    let mut command = Command::new(elephc_bin());
    apply_hermetic_environment(&mut command);
    command
}

/// A throwaway working directory plus an isolated key directory for attestation tests.
///
/// Attestation commands read `[attestation]` from the invoking project's `elephc.toml` and fall
/// back to `~/.config/elephc` for keys. Running them from the repository root would make the
/// contract depend on the checkout's own manifest and on the developer's real key store.
struct Scratch {
    /// The working directory the child process runs in; it starts empty on purpose.
    dir: PathBuf,
    /// The `ELEPHC_KEY_DIR` value, always outside the real `~/.config/elephc`.
    key_dir: PathBuf,
}

impl Scratch {
    /// Creates a fresh scratch directory with an empty private key directory inside it.
    fn new(label: &str) -> Self {
        static COUNTER: AtomicUsize = AtomicUsize::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |elapsed| elapsed.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "elephc-cli-{label}-{}-{id}-{stamp}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch directory");
        let key_dir = dir.join("keys");
        std::fs::create_dir_all(&key_dir).expect("create scratch key directory");
        Self { dir, key_dir }
    }
}

impl Drop for Scratch {
    /// Best-effort cleanup; a failed removal must not mask an assertion.
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// Returns a command for the binary under test rooted in `scratch`.
fn elephc_in(scratch: &Scratch) -> Command {
    let mut command = elephc();
    command.current_dir(&scratch.dir);
    command.env("ELEPHC_KEY_DIR", &scratch.key_dir);
    command
}

/// Runs the binary with `args` and captures stdout, stderr and the exit status.
fn run(args: &[&str]) -> Output {
    elephc().args(args).output().expect("spawn elephc")
}

/// Runs the binary with `args` inside `scratch` and captures stdout, stderr and the exit status.
fn run_in(scratch: &Scratch, args: &[&str]) -> Output {
    elephc_in(scratch).args(args).output().expect("spawn elephc")
}

/// True when a CLI case exercises the `attest` group or a signing/attestation build flag.
fn is_attestation_case(args: &[&str]) -> bool {
    args.iter()
        .any(|arg| matches!(*arg, "attest" | "--sign" | "--attestation"))
}

/// Runs one table case in `scratch` when it touches attestation, otherwise at the repository.
fn success_case(scratch: &Scratch, args: &[&str]) -> String {
    if is_attestation_case(args) {
        success_in(scratch, args)
    } else {
        success(args)
    }
}

/// Runs the binary under a pseudo-terminal so terminal-only output can be asserted.
///
/// `script` is the portable way to allocate a PTY: macOS takes the command and its
/// arguments directly, util-linux takes one shell command string. The spawned `script`
/// process carries the same hermetic environment as [`elephc`], which it forwards to the
/// command it runs, so a developer key store or config home can never leak into a PTY case.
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
    apply_hermetic_environment(&mut command);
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
    success_with(elephc(), args)
}

/// Asserts a successful run inside `scratch` with empty stderr and returns stdout.
fn success_in(scratch: &Scratch, args: &[&str]) -> String {
    success_with(elephc_in(scratch), args)
}

/// Runs `command` with `args` and asserts success, empty stderr and captures stdout.
fn success_with(mut command: Command, args: &[&str]) -> String {
    let output = command.args(args).output().expect("spawn elephc");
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
    usage_error_with(elephc(), args, needle);
}

/// Asserts a usage failure inside `scratch`: exit 1, empty stdout and a stderr substring.
fn usage_error_in(scratch: &Scratch, args: &[&str], needle: &str) {
    usage_error_with(elephc_in(scratch), args, needle);
}

/// Runs `command` with `args` and asserts the usage-failure contract.
fn usage_error_with(mut command: Command, args: &[&str], needle: &str) {
    let output = command.args(args).output().expect("spawn elephc");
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
    for needle in ["Usage: elephc", "BUILD:", "OBSERVE:", "MANAGE:", "help [COMMAND]", "build <source-file>", "attest <SUBCOMMAND>"] {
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
    let scratch = Scratch::new("help-topics");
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
        (&["help", "attest"], "Usage: elephc attest", "keygen"),
        (&["attest", "keygen", "--help"], "Usage: elephc attest keygen", "--public-out"),
        (&["attest", "sign", "--help"], "Usage: elephc attest sign", "--attestation"),
        (&["attest", "verify", "--help"], "Usage: elephc attest verify", "--require-algorithm"),
        (&["attest", "verify-statement", "--help"], "Usage: elephc attest verify-statement", "--signature"),
        (&["attest", "verify-statement", "--help"], "Usage: elephc attest verify-statement", "--require-key VALUE"),
        (&["attest", "verify-statement", "--help"], "Usage: elephc attest verify-statement", "--at WHEN"),
        (&["attest", "key-id", "--help"], "Usage: elephc attest key-id", "ML-DSA-87:SHA384:"),
    ];
    for &(args, first, needle) in cases {
        let text = success_case(&scratch, args);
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
    assert_eq!(success(&["help", "doctor"]), success(&["doctor", "--help"]));
    assert_eq!(success(&["help", "init"]), success(&["init", "--help"]));
    assert_eq!(
        success_in(&scratch, &["help", "attest"]),
        success_in(&scratch, &["attest", "--help"])
    );
    for subcommand in ["keygen", "sign", "verify", "verify-statement", "key-id"] {
        assert_eq!(
            success_in(&scratch, &["attest", subcommand, "--help"]),
            success_in(&scratch, &["attest", subcommand, "-h"]),
            "attest {subcommand} help flags disagree"
        );
    }
}

/// Attestation commands share one usage-error contract: exit 5 and their scoped help.
#[test]
fn attestation_commands_report_usage_errors_with_their_scoped_help() {
    let scratch = Scratch::new("attest-usage");
    let cases: &[(&[&str], &str)] = &[
        (&["attest", "keygen", "extra", "second"], "Usage: elephc attest keygen"),
        (&["attest", "sign"], "Usage: elephc attest sign"),
        (&["attest", "verify"], "Usage: elephc attest verify"),
        (&["attest", "verify-statement"], "Usage: elephc attest verify-statement"),
        (&["attest", "key-id"], "Usage: elephc attest key-id"),
        (&["attest", "unknown-subcommand"], "Usage: elephc attest <SUBCOMMAND>"),
    ];
    for &(args, help) in cases {
        let output = run_in(&scratch, args);
        assert_eq!(
            output.status.code(),
            Some(5),
            "`elephc {}` should exit 5: {}",
            args.join(" "),
            stderr(&output)
        );
        assert!(
            stdout(&output).is_empty(),
            "`elephc {}` wrote to stdout on a usage error",
            args.join(" ")
        );
        assert!(
            stderr(&output).contains(help),
            "`elephc {}` stderr is missing {help:?}: {}",
            args.join(" "),
            stderr(&output)
        );
    }
}

/// Every command accepts both `--help` and `-h`, and both render the same reference.
#[test]
fn short_and_long_help_flags_match_on_every_command() {
    let scratch = Scratch::new("help-flags");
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
        (&["attest", "-h"], &["attest", "--help"]),
        (&["attest", "keygen", "-h"], &["attest", "keygen", "--help"]),
        (&["attest", "sign", "-h"], &["attest", "sign", "--help"]),
        (&["attest", "verify", "-h"], &["attest", "verify", "--help"]),
        (
            &["attest", "verify-statement", "-h"],
            &["attest", "verify-statement", "--help"],
        ),
        (&["attest", "key-id", "-h"], &["attest", "key-id", "--help"]),
    ];
    for &(short, long) in cases {
        assert_eq!(
            success_case(&scratch, short),
            success_case(&scratch, long),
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
    let scratch = Scratch::new("help-newline");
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
        &["help", "attest"],
        &["attest"],
        &["attest", "--help"],
        &["attest", "keygen", "--help"],
        &["attest", "sign", "--help"],
        &["attest", "verify", "--help"],
        &["attest", "verify-statement", "--help"],
        &["attest", "key-id", "--help"],
    ];
    for &args in cases {
        let text = success_case(&scratch, args);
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

/// The old top-level attestation commands point at their `attest` subcommand.
#[test]
fn old_attestation_commands_hint_at_the_grouped_commands() {
    let scratch = Scratch::new("attest-legacy");
    for command in ["keygen", "verify", "verify-statement"] {
        usage_error_in(
            &scratch,
            &[command],
            &format!("use `elephc attest {command}`"),
        );
    }
}

/// An unknown `attest` subcommand suggests the closest command, or `sign` for a file.
#[test]
fn unknown_attest_subcommands_are_guided() {
    let scratch = Scratch::new("attest-guess");
    let typo = run_in(&scratch, &["attest", "verfy"]);
    assert_eq!(typo.status.code(), Some(5));
    assert!(stdout(&typo).is_empty());
    assert!(
        stderr(&typo).contains("did you mean `elephc attest verify`?"),
        "{}",
        stderr(&typo)
    );
    assert!(stderr(&typo).contains("Usage: elephc attest <SUBCOMMAND>"));

    let path = scratch.dir.join("artifact");
    std::fs::write(&path, b"binary").expect("write fixture");
    let file = path.to_str().expect("utf-8 scratch path");
    let output = run_in(&scratch, &["attest", file]);
    assert_eq!(output.status.code(), Some(5));
    assert!(
        stderr(&output).contains(&format!("did you mean `elephc attest sign {file}`?")),
        "{}",
        stderr(&output)
    );
}

/// A bare `--sign` with nothing configured names the keygen and config hints.
#[test]
fn bare_sign_shows_the_keygen_and_config_hints() {
    let scratch = Scratch::new("bare-sign");
    let output = run_in(&scratch, &["build", "--sign", "main.php"]);
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    let err = stderr(&output);
    assert!(err.contains("no signing key is configured"), "{err}");
    assert!(err.contains("attest keygen"), "{err}");
    assert!(err.contains("ELEPHC_SIGNING_KEY"), "{err}");
    assert!(err.contains("[attestation]"), "{err}");
    assert!(!err.contains("no source file given"), "{err}");
}

/// A malformed `[attestation]` table refuses `build --sign` with exit 5, not 1.
#[test]
fn build_sign_maps_attestation_config_errors_to_usage() {
    let scratch = Scratch::new("attest-config");
    std::fs::write(scratch.dir.join("main.php"), "<?php echo 1;\n").expect("write source");
    std::fs::write(
        scratch.dir.join("elephc.toml"),
        "[attestation]\ntrsut = [\"x\"]\n",
    )
    .expect("write invalid manifest");

    let output = elephc_in(&scratch)
        .args(["build", "--sign", "main.php"])
        .output()
        .expect("spawn build --sign");
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(stderr(&output).contains("[attestation]"), "{}", stderr(&output));
}

/// `attest keygen --help` documents the default key directory and `--allow-in-project`.
#[test]
fn keygen_help_documents_the_default_location_and_in_project_flag() {
    let scratch = Scratch::new("keygen-help");
    let text = success_in(&scratch, &["attest", "keygen", "--help"]);
    assert!(text.contains("--allow-in-project"), "{text}");
    assert!(text.contains("ELEPHC_KEY_DIR"), "{text}");
    assert!(text.contains("$HOME/.config/elephc/keys"), "{text}");
}

/// A missing attestation is exit 5 and ends with exactly one actionable hint line.
#[test]
fn attest_verify_missing_attestation_prints_a_hint() {
    let scratch = Scratch::new("attest-hint");
    let key = scratch.dir.join("build.key");
    let keygen = elephc_in(&scratch)
        .args(["attest", "keygen", "--out"])
        .arg(&key)
        .output()
        .expect("run keygen fixture");
    assert!(keygen.status.success(), "{}", stderr(&keygen));

    let output = elephc_in(&scratch)
        .args(["attest", "verify"])
        .arg(scratch.dir.join("main"))
        .arg("--trust")
        .arg(scratch.dir.join("build.pub"))
        .output()
        .expect("verify without an attestation");
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    assert!(stdout(&output).is_empty(), "{}", stdout(&output));
    let err = stderr(&output);
    assert!(
        err.contains("hint: run `elephc attest sign <bin>`"),
        "{err}"
    );
    assert_eq!(err.matches("hint:").count(), 1, "{err}");
}

/// The `--json` failure object keeps its exact `error` value and field set.
#[test]
fn attest_verify_json_error_is_byte_stable() {
    let scratch = Scratch::new("attest-json");
    let output = run_in(
        &scratch,
        &["attest", "verify", "/nonexistent/elephc-attestation", "--json"],
    );
    assert_eq!(output.status.code(), Some(5), "{}", stderr(&output));
    let report: serde_json::Value =
        serde_json::from_slice(&output.stdout).expect("parse verify JSON");
    let mut fields = report
        .as_object()
        .expect("JSON object")
        .keys()
        .map(String::as_str)
        .collect::<Vec<_>>();
    fields.sort_unstable();
    assert_eq!(fields, ["code", "error", "mismatches", "valid"]);
    assert_eq!(report["valid"], false);
    assert_eq!(report["code"], 5);
    assert_eq!(report["mismatches"], serde_json::json!([]));
    assert_eq!(
        report["error"],
        "at least one --trust is required; pass --trust <public.pem>, set ELEPHC_TRUST, or add `trust = [\"…\"]` under [attestation] in elephc.toml"
    );
}

/// `attest keygen` prints a concise summary and `attest key-id` prints only the id.
#[test]
fn attest_keygen_summary_and_key_id_are_scriptable() {
    let scratch = Scratch::new("attest-summary");
    let key = scratch.dir.join("build.key");
    let public = scratch.dir.join("build.pub");
    let keygen = elephc_in(&scratch)
        .args(["attest", "keygen", "--out"])
        .arg(&key)
        .args(["--public-out"])
        .arg(&public)
        .output()
        .expect("run keygen");
    assert!(keygen.status.success(), "{}", stderr(&keygen));
    let text = stdout(&keygen);
    assert!(
        text.starts_with("OK Generated ML-DSA-87 key pair\n"),
        "{text}"
    );
    for needle in ["  private ", "  public ", "  key id ", "[attestation]"] {
        assert!(text.contains(needle), "{text}");
    }
    assert!(stderr(&keygen).is_empty(), "{}", stderr(&keygen));

    let key_id = elephc_in(&scratch)
        .args(["attest", "key-id"])
        .arg(&public)
        .output()
        .expect("print the key id");
    assert!(key_id.status.success(), "{}", stderr(&key_id));
    let id = stdout(&key_id);
    assert_eq!(id.trim().lines().count(), 1, "{id}");
    assert!(id.trim().starts_with("ML-DSA-87:SHA384:"), "{id}");
    assert!(stderr(&key_id).is_empty(), "{}", stderr(&key_id));
}

/// `--attestation` without `--sign` is a usage error.
#[test]
fn attestation_requires_sign() {
    let scratch = Scratch::new("attest-requires-sign");
    usage_error_in(
        &scratch,
        &["build", "--attestation", "signed.json", "app.php"],
        "--attestation requires --sign",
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
    let scratch = Scratch::new("subcommand-help");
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
        (&["attest", "--help"], "keygen"),
        (&["attest", "sign", "--help"], "elephc attest sign"),
        (&["attest", "verify", "--help"], "elephc attest verify"),
        (&["attest", "key-id", "--help"], "elephc attest key-id"),
    ];
    for &(args, needle) in cases {
        let text = success_case(&scratch, args);
        assert!(text.contains(needle), "{} is missing {needle:?}", args.join(" "));
    }
}

/// Every help screen indents its option rows so the shared renderer can style them.
#[test]
fn help_screens_indent_option_rows() {
    let scratch = Scratch::new("help-indent");
    let topics = [
        "build",
        "check",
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
        "attest",
    ];
    for topic in topics {
        let text = success_case(&scratch, &["help", topic]);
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
fn monitoring_flags_are_accepted_by_check() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-monitor-flags-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("main.php");
    std::fs::write(&source, "<?php\necho 1;\n").expect("write fixture");
    let source = source.to_str().expect("utf-8 temp path");

    for flag in ["--instrument", "--apm"] {
        let output = run(&["check", flag, source]);
        assert!(output.status.success(), "`{flag}` failed: {}", stderr(&output));
        assert!(
            stdout(&output).contains("Checked"),
            "`{flag}` did not reach the checker: {}",
            stdout(&output)
        );
    }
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

/// `--color=never` on a terminal keeps the source context; only the ANSI escapes go away.
#[cfg(unix)]
#[test]
fn terminal_diagnostics_keep_context_without_color() {
    let dir = std::env::temp_dir().join(format!("elephc-cli-pty-{}", std::process::id()));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    let source = dir.join("broken.php");
    std::fs::write(&source, "<?php\necho ;\n").expect("write fixture");
    let output = run_in_pty(&[
        "check",
        "--quiet",
        "--color=never",
        source.to_str().expect("utf-8 temp path"),
    ]);
    assert_eq!(
        output.status.code(),
        Some(1),
        "pty check failed to run: {}",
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

/// `CLICOLOR_FORCE` enables auto color through a pipe, but `NO_COLOR` still wins.
#[test]
fn clicolor_force_is_bounded_by_no_color() {
    let source = std::env::temp_dir().join(format!("elephc-clicolor-{}.php", std::process::id()));
    std::fs::write(&source, "<?php $x = ;").expect("write diagnostic fixture");

    let forced = elephc()
        .env_remove("NO_COLOR")
        .env_remove("TERM")
        .env("CLICOLOR_FORCE", "1")
        .args(["check"])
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
        .args(["check"])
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
        .args(["check", "--color=never"])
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
        .args(["check", "--ascii", "--color=always"])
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
