//! Purpose:
//! Integration coverage for top-level build/native dispatch and compiler output modes.
//!
//! Called from:
//! - `cargo test` through Rust's test harness.
//!
//! Key details:
//! - Native help and managed-PCRE2 recovery diagnostics are exercised through subprocesses.
//! - Explicit build must produce an executable and reject a missing source path.
//! - Non-link modes must remain independent of installed native artifacts.

use crate::support::*;

/// The host target spelling the scan reports, for tests that assert the suggested
/// build command without hardcoding the macOS runner.
fn host_target() -> &'static str {
    if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        "macos-aarch64"
    } else if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-x86_64"
    } else if cfg!(all(target_os = "linux", target_arch = "aarch64")) {
        "linux-aarch64"
    } else {
        "macos-aarch64"
    }
}

/// A top-level-only program still produces one exact `{main}` frame when run
/// through the real compile/control-channel/monitor pipeline.
#[test]
fn test_cli_monitor_profiles_a_top_level_only_program() {
    let dir = make_cli_test_dir("elephc_cli_monitor_main_only");
    fs::write(
        dir.join("top.php"),
        "<?php\n$sum = 0; for ($i = 0; $i < 200000; $i = $i + 1) { $sum = ($sum + $i) % 100003; } echo $sum;\n",
    )
    .expect("failed to write the top-level monitoring fixture");

    let output = elephc_root_command(&dir)
        .args([
            "monitor",
            "top.php",
            "--out",
            "top.prof.json",
            "--save",
            "top.exact.json",
        ])
        .output()
        .expect("failed to run exact top-level monitor");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "top-level monitor should succeed\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(stdout.contains("exact profile"), "{stdout}");
    assert!(stdout.contains("{main}"), "the exact root is missing: {stdout}");

    let raw = fs::read_to_string(dir.join("top.prof.json"))
        .expect("top-level monitor should write its Speedscope export");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    assert!(
        doc["shared"]["frames"]
            .as_array()
            .expect("frames")
            .iter()
            .any(|frame| frame["name"] == "{main}"),
        "the export must preserve the exact root: {raw}"
    );
    let exact: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("top.exact.json")).expect("saved exact graph"),
    )
    .expect("valid exact graph");
    let nodes = exact["nodes"].as_array().expect("exact nodes");
    assert_eq!(nodes.len(), 1, "a top-level-only run has one frame: {exact}");
    assert_eq!(nodes[0]["name"], "{main}");
    assert_eq!(nodes[0]["call_count"], 1, "root must enter and exit once");
    assert!(
        exact["edges"].as_array().expect("exact edges").is_empty(),
        "the root must not call itself: {exact}"
    );
}

/// End-to-end `elephc monitor`: compiles a busy fixture, activates exact
/// instrumentation through the control channel, and writes a two-view
/// Speedscope document whose frames are PHP names — not EIR block labels or
/// runtime helpers in the folded view.
///
/// The export matters as much as the table. `--out` and `--pprof` were once
/// wired only to the sampled capture, so when the exact profile became the
/// default they wrote nothing at all — silently, including for the CI
/// regression gate, which is documented as `--out` a baseline and `--baseline`
/// it back. A test that only read the table would not have noticed.
#[test]
fn test_cli_monitor_writes_php_level_speedscope_profile() {
    let dir = make_cli_test_dir("elephc_cli_monitor");
    // The hot function is RECURSIVE on purpose: a self-recursive body cannot be
    // fully inlined away, so its frame is guaranteed in the samples — the test
    // must not depend on the best-effort inlined-frame recovery, whose address
    // bucketing varies run to run.
    fs::write(
        dir.join("busy.php"),
        "<?php\nfunction burn(int $depth) { $n = 0; for ($i = 0; $i < 2000000; $i = $i + 1) { $n = ($n + $i) % 1000003; } if ($depth > 0) { $n = ($n + burn($depth - 1)) % 1000003; } return $n; }\necho burn(4);\n",
    )
    .expect("failed to write the monitor fixture");

    let output = elephc_root_command(&dir)
        .args([
            "monitor",
            "busy.php",
            "--out",
            "busy.prof.json",
            "--save",
            "busy.exact.json",
        ])
        .output()
        .expect("failed to run elephc monitor");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "monitor should succeed\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert!(
        stdout.contains("exact profile") && stdout.contains("{main}") && stdout.contains("burn"),
        "the exact table should contain its root and the PHP function: {stdout}"
    );

    let raw = fs::read_to_string(dir.join("busy.prof.json"))
        .expect("monitor should write the speedscope file");
    let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
    let profiles = doc["profiles"].as_array().expect("profiles array");
    assert_eq!(profiles.len(), 2, "one folded view and one why view");
    for profile in profiles {
        let weights: u64 = profile["weights"]
            .as_array()
            .expect("weights")
            .iter()
            .map(|w| w.as_u64().expect("integer weight"))
            .sum();
        assert_eq!(
            weights,
            profile["endValue"].as_u64().expect("endValue"),
            "weights must partition the profile total"
        );
    }
    let frames = doc["shared"]["frames"].as_array().expect("frames");
    // `burn` may still appear as `burn (inlined)` for partially inlined
    // shallow calls; either spelling proves the PHP-level attribution worked.
    assert!(
        frames
            .iter()
            .any(|f| f["name"].as_str().is_some_and(|n| n.starts_with("burn"))),
        "frames should carry the demangled PHP name: {raw}"
    );
    assert!(
        !frames
            .iter()
            .any(|f| f["name"].as_str().is_some_and(|n| n.contains("eir_"))),
        "no EIR block label may leak into the profile: {raw}"
    );

    let exact: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("busy.exact.json")).expect("saved exact graph"),
    )
    .expect("valid exact graph");
    let nodes = exact["nodes"].as_array().expect("exact nodes");
    let main = nodes.iter().position(|node| node["name"] == "{main}").unwrap();
    let burn = nodes.iter().position(|node| node["name"] == "burn").unwrap();
    assert_eq!(nodes[main]["call_count"], 1, "root must enter exactly once");
    assert!(
        exact["edges"].as_array().expect("exact edges").iter().any(|edge| {
            edge["from"] == main && edge["to"] == burn && edge["count"] == 1
        }),
        "the ordinary call must be attributed from {{main}} to burn: {exact}"
    );
    assert!(
        !exact["edges"]
            .as_array()
            .unwrap()
            .iter()
            .any(|edge| edge["to"] == main),
        "no function may be misattributed as calling the root: {exact}"
    );
}

/// Shutdown output handlers and object destructors remain children of the
/// exact `{main}` frame instead of becoming disconnected graph roots.
#[test]
fn test_cli_monitor_keeps_shutdown_callbacks_under_main() {
    let dir = make_cli_test_dir("elephc_cli_monitor_shutdown_callbacks");
    fs::write(
        dir.join("shutdown.php"),
        r#"<?php
function shutdown_handler(string $contents, int $phase): string {
    $n = 0;
    for ($i = 0; $i < 10000; $i = $i + 1) { $n = $n + $i; }
    if ($phase < 0) { echo $n; }
    return $contents;
}
class CleanupProbe {
    public function __destruct() {
        $n = 0;
        for ($i = 0; $i < 10000; $i = $i + 1) { $n = $n + $i; }
    }
}
$probe = new CleanupProbe();
ob_start(shutdown_handler(...));
echo "profiled\n";
"#,
    )
    .expect("failed to write the shutdown monitoring fixture");

    let output = elephc_root_command(&dir)
        .args([
            "monitor",
            "shutdown.php",
            "--out",
            "shutdown.prof.json",
            "--save",
            "shutdown.exact.json",
        ])
        .output()
        .expect("failed to monitor shutdown callbacks");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "shutdown monitor should succeed\nstdout: {stdout}\nstderr: {stderr}"
    );

    let exact: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("shutdown.exact.json")).expect("saved shutdown graph"),
    )
    .expect("valid exact graph");
    let nodes = exact["nodes"].as_array().expect("exact nodes");
    let edges = exact["edges"].as_array().expect("exact edges");
    let main = nodes.iter().position(|node| node["name"] == "{main}").unwrap();
    let handler = nodes
        .iter()
        .position(|node| node["name"] == "shutdown_handler")
        .unwrap();
    let destructor = nodes
        .iter()
        .position(|node| node["name"] == "CleanupProbe::__destruct")
        .unwrap();
    for child in [handler, destructor] {
        assert!(
            edges.iter().any(|edge| {
                edge["from"] == main && edge["to"] == child && edge["count"] == 1
            }),
            "shutdown PHP work must remain below {{main}}: {exact}"
        );
    }
    assert!(
        nodes[main]["inclusive"].as_u64().unwrap()
            > nodes[main]["exclusive"].as_u64().unwrap(),
        "the root must subtract shutdown callees from self time: {exact}"
    );
}

/// Runs one clean language-level termination fixture and verifies that monitor
/// receives the complete exact graph despite bypassed generated epilogues.
fn assert_clean_language_exit_profile(tag: &str, source: &str) {
    let dir = make_cli_test_dir(tag);
    fs::write(
        dir.join("exit.php"),
        source,
    )
    .expect("failed to write the clean-exit monitoring fixture");

    let output = elephc_root_command(&dir)
        .args([
            "monitor",
            "exit.php",
            "--out",
            "exit.prof.json",
            "--save",
            "exit.exact.json",
        ])
        .output()
        .expect("failed to monitor a clean language exit");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "a clean language exit should publish a profile\nstdout: {stdout}\nstderr: {stderr}"
    );

    let exact: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("exit.exact.json")).expect("saved exit graph"),
    )
    .expect("valid exact graph");
    let nodes = exact["nodes"].as_array().expect("exact nodes");
    let main = nodes.iter().position(|node| node["name"] == "{main}").unwrap();
    let child = nodes
        .iter()
        .position(|node| node["name"] == "before_exit")
        .unwrap();
    assert_eq!(nodes[main]["call_count"], 1);
    assert!(
        exact["edges"].as_array().expect("exact edges").iter().any(|edge| {
            edge["from"] == main && edge["to"] == child && edge["count"] == 1
        }),
        "the clean exit must publish the complete rooted graph: {exact}"
    );
}

/// `exit(0)` closes and publishes the active exact stack even though normal
/// generated function and main epilogues are bypassed.
#[test]
fn test_cli_monitor_profiles_a_clean_language_exit() {
    assert_clean_language_exit_profile(
        "elephc_cli_monitor_exit_zero",
        r#"<?php
function before_exit(): int {
    $n = 0;
    for ($i = 0; $i < 10000; $i = $i + 1) { $n = $n + $i; }
    return $n;
}
$value = before_exit();
if ($value < 0) { echo $value; }
exit(0);
"#,
    );
}

/// The zero-argument `die()` lowering publishes the same rooted exact graph as
/// the status-bearing `exit(0)` path.
#[test]
fn test_cli_monitor_profiles_clean_die_without_status() {
    assert_clean_language_exit_profile(
        "elephc_cli_monitor_die_no_status",
        r#"<?php
function before_exit(): int {
    $n = 0;
    for ($i = 0; $i < 10000; $i = $i + 1) { $n = $n + $i; }
    return $n;
}
$value = before_exit();
if ($value < 0) { echo $value; }
die();
"#,
    );
}

/// An uncaught generated PHP error bypasses every ordinary epilogue just like
/// `exit()`, so it must still close and publish the exact root and live callee.
#[test]
fn test_cli_monitor_profiles_an_uncaught_codegen_error() {
    let dir = make_cli_test_dir("elephc_cli_monitor_uncaught_codegen_error");
    // The negative-value recursive branch keeps the failing function out of the
    // inliner while `$argc` still takes the direct uncaught path at runtime.
    fs::write(
        dir.join("uncaught.php"),
        r#"<?php
function fail_uncaught(int $value): int {
    if ($value < 0) { return fail_uncaught(-$value); }
    return intdiv($value, $value - $value);
}
fail_uncaught($argc);
"#,
    )
    .expect("failed to write the uncaught-error monitoring fixture");

    let output = elephc_root_command(&dir)
        .args([
            "monitor",
            "uncaught.php",
            "--out",
            "uncaught.prof.json",
            "--save",
            "uncaught.exact.json",
        ])
        .output()
        .expect("failed to monitor an uncaught generated error");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "an uncaught generated error should still publish a profile\nstdout: {stdout}\nstderr: {stderr}"
    );

    let exact: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("uncaught.exact.json"))
            .expect("saved uncaught-error graph"),
    )
    .expect("valid exact graph");
    let nodes = exact["nodes"].as_array().expect("exact nodes");
    let main = nodes.iter().position(|node| node["name"] == "{main}").unwrap();
    let failing = nodes
        .iter()
        .position(|node| node["name"] == "fail_uncaught")
        .unwrap();
    assert_eq!(nodes[main]["call_count"], 1);
    assert!(
        exact["edges"].as_array().expect("exact edges").iter().any(|edge| {
            edge["from"] == main && edge["to"] == failing && edge["count"] == 1
        }),
        "the uncaught error must publish the complete rooted graph: {exact}"
    );
}

/// Verifies both compiler version flags print the Cargo package version and exit successfully.
#[test]
fn test_cli_version_flags_report_package_version() {
    let dir = make_cli_test_dir("elephc_cli_version");
    let expected = format!("elephc {}\n", env!("CARGO_PKG_VERSION"));

    for flag in ["--version", "-V"] {
        let output = elephc_root_command(&dir)
            .arg(flag)
            .output()
            .unwrap_or_else(|error| panic!("failed to run elephc {flag}: {error}"));
        assert!(output.status.success(), "elephc {flag} should succeed");
        assert_eq!(String::from_utf8_lossy(&output.stdout), expected);
        assert!(output.stderr.is_empty(), "elephc {flag} should not write stderr");
    }

    let help = elephc_root_command(&dir)
        .arg("--help")
        .output()
        .expect("failed to run elephc --help");
    assert!(help.status.success(), "elephc --help should succeed");
    let stdout = String::from_utf8_lossy(&help.stdout);
    assert!(stdout.contains(&format!("Version: {}", env!("CARGO_PKG_VERSION"))));
    assert!(stdout.contains("-V, --version"));

    let build_help = elephc_root_command(&dir)
        .args(["build", "--help"])
        .output()
        .expect("failed to run elephc build --help");
    assert!(build_help.status.success(), "elephc build --help should succeed");
    assert!(
        String::from_utf8_lossy(&build_help.stdout)
            .contains("name `{main}` for the top-level root"),
        "the build reference must document selective monitoring roots"
    );
}

/// Verifies native help is handled before project discovery and bare native is a usage error.
#[test]
fn test_cli_native_help_and_bare_usage() {
    let dir = make_cli_test_dir("elephc_cli_native_help");

    let help = elephc_root_command(&dir)
        .args(["native", "--help"])
        .output()
        .expect("failed to run elephc native --help");
    assert!(help.status.success(), "native help should succeed");
    assert!(
        String::from_utf8_lossy(&help.stdout).contains("elephc native add"),
        "native help should print the command synopsis"
    );
    assert!(
        String::from_utf8_lossy(&help.stdout).contains("elephc native prune"),
        "native help should include explicit cache pruning"
    );

    let bare = elephc_root_command(&dir)
        .arg("native")
        .output()
        .expect("failed to run bare elephc native");
    assert!(!bare.status.success(), "bare native should be a usage error");
    let stderr = String::from_utf8_lossy(&bare.stderr);
    assert!(stderr.contains("missing native command"), "unexpected stderr: {stderr}");
    assert!(stderr.contains("elephc native install"), "missing synopsis: {stderr}");
}

/// `run` builds the executable and forwards every argument after `--` to it.
#[test]
fn test_cli_run_builds_and_forwards_program_arguments() {
    let dir = make_cli_test_dir("elephc_cli_run");
    fs::write(
        dir.join("main.php"),
        "<?php\necho $argc, '|', $argv[1], '|', $argv[2];\n",
    )
    .expect("write run fixture");

    let output = elephc_root_command(&dir)
        .args(["run", "main.php", "--", "first", "--flag", "--mascotte"])
        .output()
        .expect("run elephc run");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "run should succeed\nstdout: {stdout}\nstderr: {stderr}"
    );
    assert_eq!(
        stdout, "4|first|--flag",
        "stdout must contain the program output only: {stdout}"
    );
    assert!(
        !stdout.contains("_ooOoo_"),
        "a forwarded --mascotte must not print the compiler banner: {stdout}"
    );
    assert!(
        stderr.contains("Compiled 'main.php'"),
        "the compiler completion line must move to stderr under run: {stderr}"
    );
    assert!(dir.join("main").exists(), "run must leave the built executable behind");
}

/// The compiler mascot moves to stderr under `run`, keeping stdout program-only.
#[test]
fn test_cli_run_mascotte_keeps_stdout_program_only() {
    let dir = make_cli_test_dir("elephc_cli_run_mascotte");
    fs::write(dir.join("main.php"), "<?php echo 'program';\n").expect("write fixture");

    let output = elephc_root_command(&dir)
        .args(["run", "--mascotte", "main.php"])
        .output()
        .expect("run elephc run --mascotte");
    assert!(
        output.status.success(),
        "run --mascotte failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&output.stdout),
        "program",
        "the mascot must not reach the program's stdout"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("_ooOoo_"),
        "the mascot should be printed on stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// `run -o` executes the artifact at the requested path, creating its parent.
#[test]
fn test_cli_run_honors_output_override() {
    let dir = make_cli_test_dir("elephc_cli_run_output");
    fs::write(dir.join("custom.php"), "<?php echo 'custom';\n").expect("write fixture");

    let output = elephc_root_command(&dir)
        .args(["run", "-o", "bin/custom", "custom.php"])
        .output()
        .expect("run elephc run -o");
    assert!(
        output.status.success(),
        "run -o failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "custom");
    assert!(dir.join("bin/custom").exists(), "run must leave the artifact at -o");
    assert!(!dir.join("custom").exists(), "run -o must not also write beside the source");
}

/// `run` executes the program with elephc's own stdin, so piped input reaches it.
#[test]
fn test_cli_run_forwards_stdin() {
    use std::io::Write;
    use std::process::Stdio;

    let dir = make_cli_test_dir("elephc_cli_run_stdin");
    fs::write(
        dir.join("stdin.php"),
        "<?php echo stream_get_contents(STDIN);\n",
    )
    .expect("write fixture");

    let mut child = elephc_root_command(&dir)
        .args(["run", "stdin.php"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn elephc run");
    child
        .stdin
        .as_mut()
        .expect("stdin pipe")
        .write_all(b"piped input")
        .expect("write stdin");
    drop(child.stdin.take());
    let output = child.wait_with_output().expect("wait for elephc run");
    assert!(
        output.status.success(),
        "run with stdin failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&output.stdout), "piped input");
}

/// `run` returns the launched program's non-zero exit status unchanged.
#[test]
fn test_cli_run_propagates_the_program_exit_status() {
    let dir = make_cli_test_dir("elephc_cli_run_status");
    fs::write(dir.join("exit.php"), "<?php exit(7);\n").expect("write exit fixture");

    let output = elephc_root_command(&dir)
        .args(["run", "exit.php"])
        .output()
        .expect("run elephc run");
    assert_eq!(
        output.status.code(),
        Some(7),
        "run should propagate exit(7)\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

/// An explicit build compiles a source, while bare `build` reports missing input.
#[test]
fn test_cli_build_produces_executable_and_requires_source() {
    let dir = make_cli_test_dir("elephc_cli_build");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 'built';\n").unwrap();

    let built = elephc_root_command(&dir)
        .args(["build", "--quiet"])
        .arg(&php_path)
        .output()
        .expect("failed to run elephc build");
    assert!(
        built.status.success(),
        "elephc build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let executable = dir.join("main");
    assert!(executable.exists(), "build should produce a native executable");
    let run = Command::new(&executable).output().expect("failed to run built executable");
    assert!(run.status.success());
    assert_eq!(run.stdout, b"built");

    let bare = elephc_root_command(&dir)
        .arg("build")
        .output()
        .expect("failed to run bare elephc build");
    assert!(!bare.status.success(), "bare build should be a usage error");
    assert!(
        String::from_utf8_lossy(&bare.stderr).contains("no source file given"),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&bare.stderr)
    );

    let legacy = elephc_root_command(&dir)
        .arg(&php_path)
        .output()
        .expect("failed to run legacy source invocation");
    assert!(!legacy.status.success(), "source without build should fail");
    assert!(
        String::from_utf8_lossy(&legacy.stderr).contains("did you mean `elephc build "),
        "unexpected stderr: {}",
        String::from_utf8_lossy(&legacy.stderr)
    );
}

/// `-o` writes the final executable at the requested path instead of beside the source.
#[test]
fn test_cli_output_override_places_the_executable() {
    let dir = make_cli_test_dir("elephc_cli_output");
    fs::write(dir.join("app.php"), "<?php echo 'moved';\n").unwrap();

    // `bin/` does not exist yet: the documented `-o build/app` spelling creates it.
    let built = elephc_root_command(&dir)
        .args(["build", "--quiet", "-o", "bin/app", "app.php"])
        .output()
        .expect("failed to run elephc build -o");
    assert!(
        built.status.success(),
        "elephc build -o failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let executable = dir.join("bin/app");
    assert!(executable.exists(), "-o must place the executable at the requested path");
    assert!(!dir.join("app").exists(), "-o must not also write beside the source");

    let run = Command::new(&executable).output().expect("failed to run moved executable");
    assert!(run.status.success());
    assert_eq!(run.stdout, b"moved");
}

/// The folded `check` token gets a migration hint; `build --check` stays legacy-active,
/// and `--help` still wins in any position.
#[test]
fn test_cli_check_command_migration_hint_and_help_anywhere() {
    let dir = make_cli_test_dir("elephc_cli_check");
    fs::write(dir.join("app.php"), "<?php echo 'checked';\n").unwrap();

    let checked = elephc_root_command(&dir)
        .args(["check", "app.php"])
        .output()
        .expect("failed to run elephc check");
    assert!(!checked.status.success(), "the folded check token is refused");
    let checked_stderr = String::from_utf8_lossy(&checked.stderr);
    assert!(checked_stderr.contains("folded into elephc scan"), "{checked_stderr}");
    assert!(!dir.join("app").exists(), "a refused invocation must not produce an executable");

    let build_check = elephc_root_command(&dir)
        .args(["build", "--check", "app.php"])
        .output()
        .expect("failed to run elephc build --check");
    assert!(build_check.status.success(), "{}", String::from_utf8_lossy(&build_check.stderr));
    assert!(!dir.join("app").exists(), "build --check must not produce an executable");

    let legacy = elephc_root_command(&dir)
        .args(["--check", "app.php"])
        .output()
        .expect("failed to run legacy option-first invocation");
    assert!(!legacy.status.success(), "an option without a command should fail");
    let stderr = String::from_utf8_lossy(&legacy.stderr);
    assert!(stderr.contains("did you mean `elephc build --check app.php`?"), "unexpected stderr: {stderr}");

    let help = elephc_root_command(&dir)
        .args(["--check", "--help", "app.php"])
        .output()
        .expect("failed to run elephc --check --help");
    assert!(help.status.success(), "help must win in any position");
    let stdout = String::from_utf8_lossy(&help.stdout);
    assert!(stdout.contains("scan <source-file>"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Files behind a broken include are reported as unscannable while the healthy
/// files of the closure still get their full analysis.
#[test]
fn test_cli_scan_reports_unscannable_files_behind_a_broken_include() {
    let dir = make_cli_test_dir("elephc_cli_scan_unscannable");
    fs::write(
        dir.join("main.php"),
        "<?php\ndefine('DIR', __DIR__);\nrequire DIR . '/good.php';\nrequire DIR . '/bad.php';\nrequire DIR . '/loader.php';\necho helper();\n",
    )
    .unwrap();
    fs::write(dir.join("good.php"), "<?php function helper(): int { return 1; }\n").unwrap();
    fs::write(dir.join("bad.php"), "<?php function broken() {\n").unwrap();
    fs::write(dir.join("loader.php"), "<?php require __DIR__ . '/bad.php';\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(!scanned.status.success(), "an unscannable closure fails the scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("4 files in the file closure \u{00b7} 2 scanned \u{00b7} 2 withheld"),
        "the closure is counted once, and the two withheld files are not scanned: {stdout}"
    );
    assert!(stdout.contains("unscannable \u{00b7} 2"), "{stdout}");
    assert!(
        stdout.contains("failed to parse: Expected '}'"),
        "{stdout}"
    );
    assert!(stdout.contains("analysis withheld, because"), "{stdout}");
    assert!(stdout.contains("loader.php"), "{stdout}");
    assert!(stdout.contains("bad.php"), "{stdout}");
    // The healthy files still checked: no undefined helper noise.
    assert!(!stdout.contains("Undefined function"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A withheld include keeps its parsed declarations (a healthy caller must resolve them)
/// and drops its executable statements; blockers whose span is withheld are filtered.
#[test]
fn test_cli_scan_keeps_withheld_declarations_and_drops_withheld_code() {
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_code");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire 'lib/a.php';\necho a_fn();\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\nfunction a_fn(): string { return 'a'; }\nmissing_function();\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken() {\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("3 files in the file closure \u{00b7} 1 scanned \u{00b7} 2 withheld"),
        "{stdout}"
    );
    assert!(stdout.contains("unscannable \u{00b7} 2"), "{stdout}");
    assert!(stdout.contains("Build after fixes:"), "{stdout}");
    assert!(
        !stdout.contains("missing_function"),
        "withheld executable code must not become a blocker: {stdout}"
    );
    assert!(
        !stdout.contains("Undefined function"),
        "a healthy call to a withheld declaration must resolve: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// The synthetic prelude wrapper uses a neutral span. A withheld file's declaration can
/// sort first, but the healthy sibling declarations must survive the filter.
#[test]
fn test_cli_scan_neutral_prelude_span_keeps_healthy_declarations() {
    let dir = make_cli_test_dir("elephc_cli_scan_prelude_span");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire 'lib/a.php';\nrequire 'lib/z.php';\necho z_fn();\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\nfunction a_fn(): string { return 'a'; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/z.php"),
        "<?php\nfunction z_fn(): string { return 'z'; }\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken() {\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("4 files in the file closure \u{00b7} 2 scanned \u{00b7} 2 withheld"),
        "{stdout}"
    );
    assert!(
        !stdout.contains("Undefined function") && !stdout.contains("z_fn"),
        "the healthy declaration must survive the withheld prelude: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A profile-floor blocker names the concrete required profile in the build command,
/// not the old `<PROFILE>` shell placeholder.
#[test]
fn test_cli_scan_profile_floor_names_the_required_version() {
    let dir = make_cli_test_dir("elephc_cli_scan_profile_floor");
    fs::write(
        dir.join("app.php"),
        "<?php\nclass C { public string $name { get => 'x'; } }\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "--php-version", "8.2", "app.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Build after fixes:"), "{stdout}");
    assert!(stdout.contains("--php-version 8.4"), "{stdout}");
    assert!(!stdout.contains("<PROFILE>"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// The suggested build repeats result-affecting scan options and quotes a source path
/// with spaces; the clean label does not claim code generation ran.
#[test]
fn test_cli_scan_build_command_repeats_options() {
    let dir = make_cli_test_dir("elephc_cli_scan_build_options");
    let source = dir.join("main app.php");
    fs::write(&source, "<?php echo 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "--strict-php",
            "--strict-locals",
            "--define",
            "FOO",
            "--php-version",
            "8.4",
            "main app.php",
        ])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    let expected = format!(
        "Build with: elephc build 'main app.php' --target {} --php-version 8.4 --strict-php --strict-locals --define FOO",
        host_target()
    );
    assert!(stdout.contains(&expected), "{stdout}");
    assert!(stdout.contains("code generation was not checked"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// `--link` is an explicit link input: it contributes package needs and is repeated on
/// the suggested build command.
#[test]
fn test_cli_scan_reports_linked_bridge_packages() {
    let dir = make_cli_test_dir("elephc_cli_scan_link_packages");
    fs::write(dir.join("plain.php"), "<?php echo 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "--link", "elephc_curl", "plain.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("curl"), "{stdout}");
    assert!(stdout.contains("--link elephc_curl"), "{stdout}");
    assert!(stdout.contains("elephc native add curl"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Native remediation commands carry the scanned project's manifest and selected target,
/// so running them from another directory does not touch the wrong project or target.
#[test]
fn test_cli_scan_native_commands_include_manifest_and_target() {
    let dir = make_cli_test_dir("elephc_cli_scan_native_context");
    fs::create_dir_all(dir.join("apps/shop")).unwrap();
    fs::write(
        dir.join("apps/shop/elephc.toml"),
        "[native]\nschema = 1\n[native.dependencies]\n",
    )
    .unwrap();
    fs::write(dir.join("apps/shop/main.php"), "<?php curl_init();\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "apps/shop/main.php", "--target", "linux-aarch64", "--json", "report.json"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("--manifest-path"), "{stdout}");
    assert!(stdout.contains("--target linux-aarch64"), "{stdout}");
    let json = fs::read_to_string(dir.join("report.json")).unwrap();
    assert!(json.contains("\"manifest_path\""), "{json}");
    assert!(json.contains("elephc.toml"), "{json}");

    let _ = fs::remove_dir_all(&dir);
}

/// An autoloaded file that includes a broken file is withheld before later passes, so its
/// executable statements (a curl_init call here) do not produce package findings.
#[test]
fn test_cli_scan_withholds_autoloaded_statements_after_broken_include() {
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_autoload");
    fs::write(dir.join("composer.json"), "{\"autoload\":{\"files\":[\"entry_vendor.php\"]}}\n").unwrap();
    fs::write(
        dir.join("entry_vendor.php"),
        "<?php\nrequire_once __DIR__ . '/broken.php';\ncurl_init();\n",
    )
    .unwrap();
    fs::write(dir.join("broken.php"), "<?php\nfunction broken( {\n").unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("curl"), "withheld code must not demand curl: {stdout}");
    assert!(!stdout.contains("Declare first"), "{stdout}");
    assert!(stdout.contains("withheld"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Withholding recurses into control-flow bodies, so inlined withheld code inside an `if`
/// is dropped while declarations inside withheld control flow stay visible to healthy callers.
#[test]
fn test_cli_scan_drops_withheld_code_inside_control_flow() {
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_control_flow");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nif (getenv('X')) { require 'lib/a.php'; }\necho a_fn();\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\ncurl_init('https://example.com');\nfunction a_fn(): string { return 'a'; }\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken() {\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("curl"), "withheld control-flow code must not demand curl: {stdout}");
    assert!(!stdout.contains("Declare first"), "{stdout}");
    assert!(!stdout.contains("Undefined function"), "withheld declarations must resolve: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Withheld declarations keep their signatures but lose executable bodies, so package and
/// stub analysis cannot be driven by code in a withheld function, method or trait method.
#[test]
fn test_cli_scan_prunes_withheld_declaration_bodies() {
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_decl_bodies");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire 'lib/a.php';\necho a_fn();\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\nfunction a_fn(): string { curl_init(); return 'a'; }\nclass Hidden { public function run(): void { curl_init(); } public function with_default($h = curl_init()): void {} }\ntrait HiddenTrait { public function fetch(): void { curl_init(); } public function fetch_default($h = curl_init()): void {} }\nif (curl_init('https://example.com')) { function kept_by_header(): void {} }\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken() {\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("curl"), "withheld declaration bodies must be inert: {stdout}");
    assert!(!stdout.contains("Declare first"), "{stdout}");
    assert!(!stdout.contains("Undefined function"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Discovery-time includes are recorded before a later load failure can discard them, so a
/// report destination can never overwrite the discovered child source.
#[test]
fn test_cli_scan_protects_discovery_time_includes() {
    let dir = make_cli_test_dir("elephc_cli_scan_discovery_include");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"helper.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("helper.php"),
        "<?php\nrequire __DIR__ . '/child.php';\n",
    )
    .unwrap();
    fs::write(
        dir.join("child.php"),
        "<?php\nrequire __DIR__ . '/missing.php';\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let original = fs::read_to_string(dir.join("child.php")).unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php", "--json", "child.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(stderr.contains("would overwrite a source file"), "{stderr}");
    assert_eq!(fs::read_to_string(dir.join("child.php")).unwrap(), original);

    let _ = fs::remove_dir_all(&dir);
}

/// Each discarded child discovered inside a failing autoload file is attributed to its own
/// failing owner rather than whichever failure happened first.
#[test]
fn test_cli_scan_attributes_discarded_children_to_their_autoload_owner() {
    let dir = make_cli_test_dir("elephc_cli_scan_failed_autoload_owners");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"h1.php\",\"h2.php\"]}}\n",
    )
    .unwrap();
    for index in [1, 2] {
        fs::write(
            dir.join(format!("h{index}.php")),
            format!(
                "<?php\nrequire __DIR__ . '/child{index}.php';\nuse A\\B as X;\nuse C\\D as X;\n"
            ),
        )
        .unwrap();
        fs::write(
            dir.join(format!("child{index}.php")),
            "<?php\nfunction child_fn() { return 1; }\n",
        )
        .unwrap();
    }
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    for index in [1, 2] {
        let line = stdout
            .lines()
            .find(|line| line.contains(&format!("child{index}.php")))
            .unwrap_or_else(|| panic!("child{index} withheld row missing: {stdout}"));
        assert!(
            line.contains(&format!("h{index}.php failed to load")),
            "child{index} must name its owner h{index}: {line}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// A hardlink to a broken file is the same physical source: the closure counts it once and
/// the broken row is not duplicated.
#[cfg(unix)]
#[test]
fn test_cli_scan_deduplicates_hardlinked_broken_files() {
    let dir = make_cli_test_dir("elephc_cli_scan_hardlink_broken");
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire 'bad.php';\nrequire 'bad-link.php';\n",
    )
    .unwrap();
    fs::write(dir.join("bad.php"), "<?php function broken() {\n").unwrap();
    fs::hard_link(dir.join("bad.php"), dir.join("bad-link.php")).unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("2 files in the file closure \u{00b7} 1 scanned \u{00b7} 1 withheld"),
        "{stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Project monitoring settings describe runtime instrumentation a scan never embeds; they
/// must not inject internal flags into the scan contract or suggested build command.
#[test]
fn test_cli_scan_ignores_project_monitoring_settings() {
    let dir = make_cli_test_dir("elephc_cli_scan_project_monitoring");
    fs::write(
        dir.join("elephc.toml"),
        "[monitoring]\nenabled = true\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Build with:"), "{stdout}");
    assert!(!stdout.contains("--with-instrument"), "{stdout}");
    assert!(!stdout.contains("--with-probe"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Result-affecting link/layout options survive on the suggested build command.
#[test]
fn test_cli_scan_repeats_link_path_framework_heap_and_strict_opcache_options() {
    let dir = make_cli_test_dir("elephc_cli_scan_option_roundtrip");
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "--link",
            "elephc_curl",
            "-L",
            "/opt/example lib",
            "--framework",
            "Cocoa",
            "--heap-size",
            "268435456",
            "--strict-opcache",
            "--ini",
            "demo=\"\"bar\"\"",
            "main.php",
        ])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("--link elephc_curl"), "{stdout}");
    assert!(stdout.contains("--link-path '/opt/example lib'"), "{stdout}");
    assert!(stdout.contains("--framework Cocoa"), "{stdout}");
    assert!(stdout.contains("--heap-size 268435456"), "{stdout}");
    assert!(stdout.contains("--strict-opcache"), "{stdout}");
    assert!(stdout.contains("--ini 'demo=\"\"bar\"\"'"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Help wins over a malformed global color flag and performs no scan or sidecar write.
#[test]
fn test_cli_scan_help_wins_over_malformed_color() {
    let dir = make_cli_test_dir("elephc_cli_scan_help_color");
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--color", "--help", "main.php", "--json", "report.json"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Usage: elephc scan"), "{stdout}");
    assert!(!dir.join("report.json").exists(), "help must not run the scan");

    let _ = fs::remove_dir_all(&dir);
}

/// A symlinked project manifest surfaces a native-manifest error once a package is needed,
/// instead of silently dropping the declared-package context.
#[cfg(unix)]
#[test]
fn test_cli_scan_reports_symlinked_manifest_discovery_error() {
    let dir = make_cli_test_dir("elephc_cli_scan_symlink_manifest");
    fs::write(dir.join("real.toml"), "[native]\nschema = 1\n").unwrap();
    std::os::unix::fs::symlink(dir.join("real.toml"), dir.join("elephc.toml")).unwrap();
    fs::write(dir.join("main.php"), "<?php\n$ch = curl_init('https://example.com');\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=advisory", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2), "the manifest problem is a package-tier finding");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("native manifest"), "{stdout}");
    assert!(stdout.contains("package"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Scan-refused flag combinations always report the scan contract, never an earlier
/// build-only consistency error.
#[test]
fn test_cli_scan_refusals_precede_build_consistency_checks() {
    let dir = make_cli_test_dir("elephc_cli_scan_refusal_order");
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let cases: &[&[&str]] = &[
        &["scan", "--web", "--emit=staticlib", "main.php"],
        &["scan", "--apm", "--emit=phpext", "main.php"],
        &["scan", "--instrument", "--emit=cdylib", "main.php"],
        &["scan", "--check", "-o", "out", "main.php"],
        &["scan", "--check", "--emit-ir", "main.php"],
    ];
    for args in cases {
        let scanned = elephc_root_command(&dir)
            .args(*args)
            .output()
            .expect("failed to run elephc scan");
        assert_eq!(scanned.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&scanned.stderr);
        assert!(
            stderr.contains("capability report")
                || stderr.contains("legacy analysis mode"),
            "{args:?}: {stderr}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

/// The autoload prelude probe reruns autoload on a clone; its discoveries must not leak into
/// scanner counts or withheld rows when the real pass skips that class.
#[test]
fn test_cli_scan_probe_autoload_does_not_contaminate_scanner_state() {
    let dir = make_cli_test_dir("elephc_cli_scan_probe_state");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"classmap\":[\"pdo.php\"]}}\n",
    )
    .unwrap();
    fs::write(dir.join("pdo.php"), "<?php\nclass PDO {}\n").unwrap();
    fs::write(dir.join("main.php"), "<?php\n$pdo = new PDO('sqlite::memory:');\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(scanned.status.success(), "{stdout}{}", String::from_utf8_lossy(&scanned.stderr));
    assert!(stdout.contains("1 file in the file closure"), "{stdout}");
    assert!(stdout.contains("0 withheld"), "{stdout}");
    assert!(!stdout.contains("unscannable]"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A site-less vendor package row derived only from a withheld autoloaded file is removed
/// at the checker-error terminal too.
#[test]
fn test_cli_scan_withheld_autoload_drops_site_less_vendor_package() {
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_vendor_package");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"helper.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("helper.php"),
        "<?php\nrequire __DIR__ . '/broken.php';\ncurl_init();\n",
    )
    .unwrap();
    fs::write(dir.join("broken.php"), "<?php function broken( {\n").unwrap();
    fs::write(dir.join("main.php"), "<?php\nmissing_function();\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("curl"), "withheld vendor code must not demand curl: {stdout}");
    assert!(!stdout.contains("Declare first"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A healthy autoloaded file still contributes its package need when another autoload file
/// is withheld behind a broken include; only the withheld file's own code stays inert.
#[test]
fn test_cli_scan_keeps_healthy_autoload_package_beside_withheld_file() {
    let dir = make_cli_test_dir("elephc_cli_scan_healthy_autoload_withheld");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"healthy.php\",\"helper.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("healthy.php"),
        "<?php\n$ch = curl_init('https://example.com');\n",
    )
    .unwrap();
    fs::write(
        dir.join("helper.php"),
        "<?php\nrequire __DIR__ . '/broken.php';\nfinfo_open();\n",
    )
    .unwrap();
    fs::write(dir.join("broken.php"), "<?php function broken( {\n").unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("curl"), "healthy vendor code still needs curl: {stdout}");
    assert!(!stdout.contains("fileinfo"), "withheld vendor code must not demand fileinfo: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// One physical autoload file that is both an ancestor of a broken include and itself
/// fails to load appears once, not once in each list.
#[test]
fn test_cli_scan_deduplicates_broken_and_withheld_autoload_rows() {
    let dir = make_cli_test_dir("elephc_cli_scan_dup_broken_withheld");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"helper.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("helper.php"),
        "<?php\nrequire __DIR__ . '/broken.php';\nuse A\\B as X;\nuse C\\D as X;\n",
    )
    .unwrap();
    fs::write(dir.join("broken.php"), "<?php function broken( {\n").unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    let helper_rows = stdout.lines().filter(|line| line.contains("helper.php")).count();
    assert_eq!(helper_rows, 1, "the helper must have one unscannable row: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A source file discovered inside an autoloaded file stays protected when loading that
/// autoloaded file fails later (here a name-resolution error), so a report cannot
/// overwrite it.
#[test]
fn test_cli_scan_protects_includes_discovered_inside_failed_autoload() {
    let dir = make_cli_test_dir("elephc_cli_scan_failed_autoload_include");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"helpers.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("helpers.php"),
        "<?php\nrequire_once __DIR__ . '/child.php';\nuse A\\B as Alias;\nuse C\\D as Alias;\n",
    )
    .unwrap();
    fs::write(
        dir.join("child.php"),
        "<?php\nfunction child_helper() { return 1; }\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let original = fs::read_to_string(dir.join("child.php")).unwrap();

    for flag in ["--json", "--html"] {
        let scanned = elephc_root_command(&dir)
            .args(["scan", "main.php", flag, "child.php"])
            .output()
            .expect("failed to run elephc scan");
        assert_eq!(scanned.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&scanned.stderr);
        assert!(
            stderr.contains("would overwrite a source file"),
            "{flag}: {stderr}"
        );
        assert_eq!(
            fs::read_to_string(dir.join("child.php")).unwrap(),
            original,
            "{flag} must not overwrite an included source"
        );
    }

    let textual = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&textual.stdout);
    assert!(
        stdout.contains("3 files in the file closure \u{00b7} 1 scanned \u{00b7} 2 withheld"),
        "the discovered child must count as withheld, leaving only the entry scanned: {stdout}"
    );
    assert!(
        stdout.contains("failed to load: Duplicate import alias"),
        "a name-resolution failure is a load failure, not a parse failure: {stdout}"
    );

    elephc_root_command(&dir)
        .args(["scan", "main.php", "--json", "report.json"])
        .output()
        .expect("failed to run elephc scan");
    let report = fs::read_to_string(dir.join("report.json")).unwrap();
    assert!(
        report.contains("\"total\": 3") || report.contains("\"total\":3"),
        "JSON closure total must include the discovered child: {report}"
    );

    elephc_root_command(&dir)
        .args(["scan", "main.php", "--html", "report.html"])
        .output()
        .expect("failed to run elephc scan");
    let page = fs::read_to_string(dir.join("report.html")).unwrap();
    assert!(
        page.contains("\"total\":3") || page.contains("\"total\": 3"),
        "HTML closure total must include the discovered child"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// A healthy source include inside an already-withheld chain is still protected from
/// report destinations even though its loading was skipped.
#[test]
fn test_cli_scan_protects_withheld_chain_include_targets() {
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_include_target");
    fs::write(dir.join("main.php"), "<?php\nrequire 'lib/a.php';\n").unwrap();
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire 'bad.php';\nrequire 'healthy.php';\necho 1;\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken( {\n").unwrap();
    fs::write(dir.join("lib/healthy.php"), "<?php echo \"healthy\";\n").unwrap();
    let original = fs::read_to_string(dir.join("lib/healthy.php")).unwrap();

    for flag in ["--json", "--html"] {
        let scanned = elephc_root_command(&dir)
            .args(["scan", "main.php", flag, "lib/healthy.php"])
            .output()
            .expect("failed to scan withheld chain fixture");
        assert_eq!(scanned.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&scanned.stderr);
        assert!(
            stderr.contains("would overwrite a source file"),
            "{flag}: {stderr}"
        );
        assert_eq!(
            fs::read_to_string(dir.join("lib/healthy.php")).unwrap(),
            original,
            "{flag} must not overwrite a withheld-chain include target"
        );
    }

    // The protected target exists only to guard report destinations; it is not part of the
    // analyzed/withheld file closure totals.
    let reported = elephc_root_command(&dir)
        .args(["scan", "main.php", "--json", "report.json"])
        .output()
        .expect("failed to scan withheld chain count fixture");
    assert_eq!(reported.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&reported.stdout);
    assert!(
        stdout.contains("3 files in the file closure \u{00b7} 1 scanned \u{00b7} 2 withheld"),
        "{stdout}"
    );
    let report: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("report.json")).unwrap(),
    )
    .expect("valid scan JSON");
    assert_eq!(report["files"]["total"], 3);
    assert_eq!(report["files"]["scanned"], 1);
    assert_eq!(report["files"]["unscannable"], 2);

    let _ = fs::remove_dir_all(&dir);
}

/// Two lexical spellings of the same destination are one file: `sub/../report.json` and
/// `report.json` must be refused, not silently overwrite each other.
#[test]
fn test_cli_scan_refuses_aliased_report_destinations() {
    let dir = make_cli_test_dir("elephc_cli_scan_aliased_reports");
    fs::write(dir.join("main.php"), "<?php echo 1;\n").unwrap();
    fs::create_dir_all(dir.join("sub")).unwrap();

    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "main.php",
            "--json",
            "sub/../report.json",
            "--html",
            "report.json",
        ])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(
        stderr.contains("--json and --html must use different paths"),
        "{stderr}"
    );
    assert!(!dir.join("report.json").exists(), "an aliased report must not be written");

    let _ = fs::remove_dir_all(&dir);
}

/// A hardlink is the same source file: a report destination must not clobber the entry.
#[cfg(unix)]
#[test]
fn test_cli_scan_refuses_hardlinked_report_destinations() {
    let dir = make_cli_test_dir("elephc_cli_scan_hardlink_report");
    let source = dir.join("main.php");
    fs::write(&source, "<?php echo 1;\n").unwrap();
    fs::hard_link(&source, dir.join("report.json")).unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php", "--json", "report.json"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(stderr.contains("would overwrite a source file"), "{stderr}");
    assert_eq!(fs::read_to_string(&source).unwrap(), "<?php echo 1;\n");

    let _ = fs::remove_dir_all(&dir);
}

/// A symlink parent plus `..` is the symlink target's parent, not the symlink's parent:
/// the two spellings must be refused as one destination.
#[cfg(unix)]
#[test]
fn test_cli_scan_refuses_symlink_parent_report_aliases() {
    let dir = make_cli_test_dir("elephc_cli_scan_symlink_report");
    fs::create_dir_all(dir.join("real/sub")).unwrap();
    std::os::unix::fs::symlink("real/sub", dir.join("link")).unwrap();
    fs::write(dir.join("main.php"), "<?php echo 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "main.php",
            "--json",
            "link/../same.json",
            "--html",
            "real/same.json",
        ])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(stderr.contains("--json and --html must use different paths"), "{stderr}");
    assert!(!dir.join("real/same.json").exists());

    let _ = fs::remove_dir_all(&dir);
}

/// Distinct paths through a symlink parent are not an alias and must both be writable.
#[cfg(unix)]
#[test]
fn test_cli_scan_allows_distinct_symlink_parent_destinations() {
    let dir = make_cli_test_dir("elephc_cli_scan_symlink_distinct");
    fs::create_dir_all(dir.join("real/sub")).unwrap();
    std::os::unix::fs::symlink("real/sub", dir.join("link")).unwrap();
    fs::write(dir.join("main.php"), "<?php echo 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "main.php",
            "--json",
            "link/../distinct.json",
            "--html",
            "distinct.json",
        ])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    assert!(dir.join("real/distinct.json").exists());
    assert!(dir.join("distinct.json").exists());

    let _ = fs::remove_dir_all(&dir);
}

/// On a case-insensitive filesystem two absent spellings can become one file after the
/// first write; the second write must be refused and the first output removed.
#[cfg(target_os = "macos")]
#[test]
fn test_cli_scan_refuses_case_only_report_aliases() {
    let dir = make_cli_test_dir("elephc_cli_scan_case_report");
    fs::write(dir.join("main.php"), "<?php echo 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "main.php",
            "--json",
            "report.json",
            "--html",
            "REPORT.JSON",
        ])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(stderr.contains("--json and --html must use different paths"), "{stderr}");
    assert!(!dir.join("report.json").exists());

    let _ = fs::remove_dir_all(&dir);
}

/// An iOS scan cannot suggest a standalone build: the suggested command carries the
/// library mode the target supports.
#[test]
fn test_cli_scan_ios_build_command_uses_library_mode() {
    let dir = make_cli_test_dir("elephc_cli_scan_ios_command");
    fs::write(dir.join("main.php"), "<?php echo 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "--target", "ios-arm64", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("Build with: elephc build main.php --target ios-arm64 --emit staticlib"),
        "{stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// An iOS scan suggests a library build, so it must run the export boundary validation
/// that the suggested command will run.
#[test]
fn test_cli_scan_validates_exports_before_suggesting_a_build() {
    let dir = make_cli_test_dir("elephc_cli_scan_export_validation");
    fs::write(
        dir.join("main.php"),
        "<?php\n#[Export]\nfunction roundtrip(string $input): string { exit(7); }\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "--target", "ios-arm64", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("exit/die cannot return"), "{stdout}");
    assert!(stdout.contains("Build after fixes:"), "{stdout}");

    // On the host the suggested build is an executable, which never runs the cdylib
    // export validator, so the same program must not be a proven blocker there.
    let host = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan on host");
    let host_stdout = String::from_utf8_lossy(&host.stdout);
    assert!(!host_stdout.contains("exit/die cannot return"), "{host_stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A cdylib export whose signature is outside the shared ABI becomes a blocking export
/// finding at the scan terminal instead of aborting scan with exit 1 and no report.
#[test]
fn test_cli_scan_reports_export_signature_refusal_as_blocker() {
    let dir = make_cli_test_dir("elephc_cli_scan_export_signature_blocker");
    fs::write(
        dir.join("main.php"),
        "<?php\n#[Export]\nfunction native_array(array $values): array { return $values; }\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--json", "report.json", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("exported function 'native_array'"), "{stdout}");
    assert!(stdout.contains("Result: 0 packages · 1 blocker"), "{stdout}");
    assert!(stdout.contains("Build after fixes:"), "{stdout}");
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(!stderr.contains("error["), "the refusal must stay in the report: {stderr}");
    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap())
            .expect("valid scan JSON");
    assert_eq!(report["summary"]["blockers"], 1);

    let built = elephc_root_command(&dir)
        .args(["build", "main.php"])
        .output()
        .expect("failed to run elephc build");
    assert!(!built.status.success(), "the same export must fail a cdylib build");
    let _ = fs::remove_dir_all(&dir);
}

/// A withheld ancestor's namespace/import context markers survive `drop_withheld`, so its
/// kept declarations resolve in their real namespace and do not fabricate duplicate-class
/// blockers against a global declaration.
#[test]
fn test_cli_scan_keeps_withheld_namespace_context() {
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_namespace");
    fs::write(dir.join("bad.php"), "<?php\nfunction broken( {\n").unwrap();
    fs::write(
        dir.join("a.php"),
        "<?php\nnamespace Test;\nrequire __DIR__ . '/bad.php';\nclass Healthy {}\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/a.php';\nclass Healthy {}\n$x = new \\Test\\Healthy();\necho \"ok\";\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("Undefined class"), "{stdout}");
    assert!(!stdout.contains("Duplicate class declaration"), "{stdout}");
    assert!(stdout.contains("2 withheld"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A forced `--with-*` package survives dead-code reconciliation even when the same
/// capability is only referenced by an unreachable function; the forced build still needs it.
#[test]
fn test_cli_scan_keeps_forced_packages_for_dead_source() {
    let dir = make_cli_test_dir("elephc_cli_scan_forced_dead");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction never_called(): void { finfo_open(); }\necho 1;\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "--with-fileinfo", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("--with-fileinfo"), "{stdout}");
    assert!(stdout.contains("libmagic"), "{stdout}");
    assert!(stdout.contains("elephc native add libmagic"), "{stdout}");
    assert!(!stdout.contains("fileinfo requires"), "{stdout}");
    assert!(stdout.contains("Result: 1 package"), "forced row must not duplicate packages: {stdout}");

    // Forced eval reachability keeps dead-declaration package rows with their source site
    // instead of reducing them to generic runtime-features rows.
    fs::write(
        dir.join("eval_dead.php"),
        "<?php\nfunction never_called_eval(): void { finfo_open(); }\necho 1;\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--with-eval", "eval_dead.php"])
        .output()
        .expect("failed to run elephc scan --with-eval");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("fileinfo requires the managed package(s): libmagic"),
        "{stdout}"
    );
    assert!(stdout.contains("eval_dead.php:2:"), "site attribution must survive: {stdout}");

    // A live forced capability is attributed to its source row and not duplicated by a
    // second --with-* package row.
    fs::write(
        dir.join("live.php"),
        "<?php\n$ch = curl_init('https://example.com');\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--with-curl", "live.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Result: 1 package"), "{stdout}");
    assert_eq!(stdout.matches("package[").count(), 1, "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A live callback-hazard prelude widens the link plan, so a dead fileinfo call behind a
/// live curl call keeps the libmagic/pcre2 runtime rows that `build --emit=ir` also links.
#[test]
fn test_cli_scan_dead_fileinfo_behind_live_curl_matches_build_ir() {
    let dir = make_cli_test_dir("elephc_cli_scan_dead_fileinfo_live_curl");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction never_called(): void { finfo_open(); }\n$ch = curl_init('https://example.com');\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("managed package(s): libmagic"), "{stdout}");
    assert!(stdout.contains("managed package(s): pcre2"), "{stdout}");
    assert!(stdout.contains("curl_* requires the managed package(s): curl"), "{stdout}");
    assert!(stdout.contains("Result: 3 packages"), "{stdout}");

    let built = elephc_root_command(&dir)
        .args(["build", "--emit=ir", "main.php"])
        .output()
        .expect("failed to emit EIR");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let ir = String::from_utf8_lossy(&built.stdout);
    assert!(ir.contains("finfo_open"), "live curl prelude keeps dead fileinfo in the build: {ir}");
    assert!(ir.contains("curl_init"), "live curl remains in the build: {ir}");

    let _ = fs::remove_dir_all(&dir);
}

/// A checker-error terminal cannot run reachability pruning, but an unused extern declaration
/// still never pins its bridge library or managed packages.
#[test]
fn test_cli_scan_checker_error_keeps_unused_extern_link_inert() {
    let dir = make_cli_test_dir("elephc_cli_scan_unused_extern_checker_error");
    fs::write(
        dir.join("main.php"),
        "<?php\nextern \"elephc_curl\" { function probe_only(): int; }\nfunction bad(): int { return \"x\"; }\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan at checker terminal");
    assert_eq!(scanned.status.code(), Some(2), "{}", String::from_utf8_lossy(&scanned.stdout));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Function 'bad' return type expects int, got string"), "{stdout}");
    assert!(!stdout.contains("package["), "unused extern must not pin curl: {stdout}");
    assert!(!stdout.contains("curl"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Overlapping forced `--with-*` flags merge into one deterministic package row, and JSON/HTML
/// report one ownership entry per package.
#[test]
fn test_cli_scan_overlapping_forced_flags_merge_package_rows() {
    let dir = make_cli_test_dir("elephc_cli_scan_forced_overlap");
    fs::write(dir.join("plain.php"), "<?php\necho 1;\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "--with-fileinfo",
            "--with-regex",
            "--json",
            "report.json",
            "--html",
            "report.html",
            "plain.php",
        ])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Result: 1 package"), "{stdout}");
    assert_eq!(stdout.matches("package[").count(), 1, "{stdout}");
    assert!(stdout.contains("managed package(s): libmagic, pcre2"), "{stdout}");

    let report: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(dir.join("report.json")).unwrap())
            .expect("valid scan JSON");
    let findings = report["findings"].as_array().expect("findings array");
    assert_eq!(findings.len(), 1, "{findings:?}");
    assert_eq!(findings[0]["symbol"], "--with-fileinfo");
    let packages = findings[0]["remediation"]["packages"].as_array().expect("packages");
    assert_eq!(packages.len(), 2, "{packages:?}");
    assert_eq!(packages[0], "libmagic");
    assert_eq!(packages[1], "pcre2");

    let page = fs::read_to_string(dir.join("report.html")).unwrap();
    let marker = "const DATA = ";
    let start = page.find(marker).expect("data marker") + marker.len();
    let end = page[start..].find(";\n").expect("data terminator");
    let data: serde_json::Value = serde_json::from_str(&page[start..start + end]).expect("payload");
    let html_findings = data["findings"].as_array().expect("html findings");
    assert_eq!(html_findings.len(), 1, "{html_findings:?}");
    assert_eq!(html_findings[0]["remediation"]["packages"].as_array().unwrap().len(), 2);

    let _ = fs::remove_dir_all(&dir);
}

/// A FIFO is not a regular report destination: scan refuses it instead of replacing it.
#[cfg(unix)]
#[test]
fn test_cli_scan_refuses_special_file_destinations() {
    use std::os::unix::fs::FileTypeExt as _;
    let dir = make_cli_test_dir("elephc_cli_scan_fifo_destination");
    fs::write(dir.join("main.php"), "<?php echo 1;\n").unwrap();
    let fifo = dir.join("report.fifo");
    let status = std::process::Command::new("mkfifo").arg(&fifo).status();
    assert!(status.is_ok_and(|status| status.success()), "mkfifo must be available");

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php", "--json", "report.fifo"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(stderr.contains("must name a regular file"), "{stderr}");
    let metadata = fs::symlink_metadata(&fifo).unwrap();
    assert!(metadata.file_type().is_fifo(), "the FIFO must be left untouched");

    // A final destination symlink is refused without rewriting its target.
    fs::write(dir.join("victim.txt"), "original").unwrap();
    let link = dir.join("report.json");
    std::os::unix::fs::symlink(dir.join("victim.txt"), &link).unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php", "--json", "report.json"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(1));
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(stderr.contains("symbolic link"), "{stderr}");
    assert_eq!(fs::read_to_string(dir.join("victim.txt")).unwrap(), "original");

    let _ = fs::remove_dir_all(&dir);
}

/// A sidecar write failure exits 1 before the text verdict is printed, so the report
/// never says `exit 0` for a process that failed.
#[test]
fn test_cli_scan_report_write_failure_exits_one() {
    let dir = make_cli_test_dir("elephc_cli_scan_report_write_failure");
    fs::write(dir.join("main.php"), "<?php echo 1;\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "main.php",
            "--json",
            "report.json",
            "--html",
            "missing/report.html",
        ])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(1));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("exit 0"), "a failed sidecar must not print a clean verdict: {stdout}");
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(stderr.contains("cannot write the scan page"), "{stderr}");
    assert!(
        !dir.join("report.json").exists(),
        "staged sidecars must not publish JSON when the HTML write fails"
    );
    let leftovers: Vec<String> = fs::read_dir(&dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .filter(|name| name != "main.php")
        .collect();
    assert!(leftovers.is_empty(), "staging temporaries must be cleaned up: {leftovers:?}");

    let _ = fs::remove_dir_all(&dir);
}

/// A clean scan must not claim code generation succeeded. This is the exact fixture
/// phcorp used: it scans clean, then the EIR backend rejects `str_repeat` with an Int
/// argument, so the report says `Build with:` and warns that codegen was not checked.
#[test]
fn test_cli_scan_clean_report_does_not_claim_codegen() {
    let dir = make_cli_test_dir("elephc_cli_scan_codegen_claim");
    fs::write(
        dir.join("main.php"),
        "<?php\necho implode(\",\", array_map(function ($x) { return str_repeat($x, 2); }, [5]));\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Build with: elephc build main.php"), "{stdout}");
    assert!(stdout.contains("code generation was not checked"), "{stdout}");
    assert!(!stdout.contains("Compiles as:"), "{stdout}");

    let built = elephc_root_command(&dir)
        .args(["build", "main.php"])
        .output()
        .expect("failed to run elephc build");
    assert!(!built.status.success(), "the EIR backend still rejects this fixture");
    let stderr = String::from_utf8_lossy(&built.stderr);
    assert!(stderr.contains("EIR backend error"), "{stderr}");
    assert!(stderr.contains("str_repeat"), "{stderr}");

    let _ = fs::remove_dir_all(&dir);
}

/// A broken include has no declaration list, so a name the checker cannot resolve is not
/// proof that the healthy caller fails to build. It is reported as unscannable instead.
#[test]
fn test_cli_scan_downgrades_names_a_broken_include_may_declare() {
    let dir = make_cli_test_dir("elephc_cli_scan_broken_names");
    fs::write(
        dir.join("broken.php"),
        "<?php\nclass Base { public function v(): int { return 1; } }\nfunction bad( {\n",
    )
    .unwrap();
    fs::write(
        dir.join("a.php"),
        "<?php\nclass A extends Base {}\nfunction a(): int { return (new A)->v(); }\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nrequire __DIR__ . '/broken.php';\nrequire __DIR__ . '/a.php';\necho a();\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("possibly caused by the broken include"),
        "{stdout}"
    );
    assert!(stdout.contains("unscannable"), "{stdout}");
    assert!(stdout.contains("0 blockers"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Dead code must not turn a capability into a package prerequisite: the sweep and the
/// checker see the pre-prune program, but the build only links what survives reachability.
#[test]
fn test_cli_scan_ignores_packages_from_dead_code() {
    let dir = make_cli_test_dir("elephc_cli_scan_dead_package");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction never_called(): void { curl_init(); }\necho 1;\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("curl_* requires"), "{stdout}");
    assert!(!stdout.contains("Declare first"), "{stdout}");

    let built = elephc_root_command(&dir)
        .args(["build", "main.php"])
        .output()
        .expect("failed to run elephc build");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));

    let _ = fs::remove_dir_all(&dir);
}

/// A dead autoloaded function cannot restore a vendor package row after reachability
/// pruning dropped its package from the final link plan.
#[test]
fn test_cli_scan_drops_dead_autoload_vendor_package_rows() {
    let dir = make_cli_test_dir("elephc_cli_scan_dead_vendor_package");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"vendor.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor.php"),
        "<?php\nfunction never_called_vendor(): void { finfo_open(); }\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1, \"\\n\";\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to scan dead autoload package");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("libmagic"), "dead vendor package must not return: {stdout}");
    assert!(!stdout.contains("fileinfo"), "dead vendor capability must not return: {stdout}");
    assert!(stdout.contains("Result: 0 packages"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A fatal scan (exit 1) writes no `--json`/`--html` sidecar, so CI must treat a missing
/// report as a failed scan. Pin the contract instead of relying on a future refactor.
#[test]
fn test_cli_scan_fatal_writes_no_sidecars() {
    let dir = make_cli_test_dir("elephc_cli_scan_fatal_sidecars");
    fs::write(dir.join("main.php"), "<?php\nfunction broken( {\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php", "--json", "report.json", "--html", "report.html"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(1));
    assert!(!dir.join("report.json").exists(), "fatal scan must not write the JSON sidecar");
    assert!(!dir.join("report.html").exists(), "fatal scan must not write the HTML sidecar");

    let _ = fs::remove_dir_all(&dir);
}

/// The stub tier is reachable end to end: a correlated `new Imagick()` receiver yields a
/// stub row, exit 0 under the default `blocking` threshold, and exit 2 under `stub`.
#[test]
fn test_cli_scan_reports_stub_tier_and_threshold() {
    let dir = make_cli_test_dir("elephc_cli_scan_stub_tier");
    fs::write(
        dir.join("main.php"),
        "<?php\n$i = new Imagick();\n$i->distortImage(0, [0, 0], false);\n",
    )
    .unwrap();

    let default = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(default.status.code(), Some(0), "{}", String::from_utf8_lossy(&default.stderr));
    let stdout = String::from_utf8_lossy(&default.stdout);
    assert!(stdout.contains("stub[main.php]"), "{stdout}");
    assert!(stdout.contains("Imagick::distortImage()"), "{stdout}");

    let stub = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "main.php"])
        .output()
        .expect("failed to run elephc scan --fail-on=stub");
    assert_eq!(stub.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&stub.stdout);
    assert!(stdout.contains("exit 2 (--fail-on=stub)"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A static local initialized to a stub receiver reports the reachable stub, while a
/// reassigned supported receiver stays clean; the built fixture also fails at run time.
#[test]
fn test_cli_scan_static_initializer_reports_reachable_stub() {
    let dir = make_cli_test_dir("elephc_cli_scan_static_initializer_stub");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction run(): void { static $i = new Imagick(); $i->distortImage(0, [], false); }\nrun();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "main.php"])
        .output()
        .expect("scan static initializer stub");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Imagick::distortImage"), "{stdout}");

    let built = elephc_root_command(&dir)
        .args(["build", "main.php"])
        .output()
        .expect("build static initializer stub");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let run = std::process::Command::new(dir.join("main")).output().unwrap();
    assert!(!run.status.success(), "the Imagick stub must throw at run time");
    let run_output = format!(
        "{}{}",
        String::from_utf8_lossy(&run.stdout),
        String::from_utf8_lossy(&run.stderr)
    );
    assert!(run_output.contains("Imagick::distortImage"), "{run_output}");

    fs::write(
        dir.join("ok.php"),
        "<?php\nclass Mine { public function distortImage(int $d, array $a, bool $b): bool { echo \"ok\"; return true; } }\nfunction run(mixed $replacement): void { static $i = new Imagick(); $i = $replacement; $i->distortImage(0, [], false); }\nrun(new Mine());\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "ok.php"])
        .output()
        .expect("scan overwritten static initializer");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("stub["), "{stdout}");
    let built = elephc_root_command(&dir)
        .args(["build", "ok.php"])
        .output()
        .expect("build overwritten static initializer");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let run = std::process::Command::new(dir.join("ok")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "ok");

    let _ = fs::remove_dir_all(&dir);
}

/// Stub findings follow reachability: a stub call in a dead function must not fail
/// `--fail-on=stub` when the build never reaches it.
#[test]
fn test_cli_scan_ignores_stubs_from_dead_code() {
    let dir = make_cli_test_dir("elephc_cli_scan_dead_stub");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction never_called(): void { $i = new Imagick(); $i->distortImage(0, [0, 0], false); }\necho 1;\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("stub["), "dead-code stubs must not be reported: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// `exit`/`die` skip `finally`, so a stub call in an exit-only finally body is not
/// executable and must not fail `--fail-on=stub`; a normally reached finally body still does.
#[test]
fn test_cli_scan_exit_skips_finally_stub_attribution() {
    let dir = make_cli_test_dir("elephc_cli_scan_exit_finally_stub");
    fs::write(
        dir.join("main.php"),
        "<?php\n$i = new Imagick();\ntry { exit(\"done\"); } finally { $i->distortImage(0, [], false); }\n",
    )
    .unwrap();

    let skipped = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "main.php"])
        .output()
        .expect("failed to run elephc scan --fail-on=stub");
    assert_eq!(skipped.status.code(), Some(0));
    let stdout = String::from_utf8_lossy(&skipped.stdout);
    assert!(
        !stdout.contains("distortImage") && stdout.contains("0 stubs"),
        "exit-only finally stub must stay unreachable: {stdout}"
    );

    fs::write(
        dir.join("main.php"),
        "<?php\n$i = new Imagick();\ntry { $x = 1; } finally { $i->distortImage(0, [], false); }\n",
    )
    .unwrap();
    let reached = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "main.php"])
        .output()
        .expect("failed to run elephc scan --fail-on=stub");
    assert_eq!(reached.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&reached.stdout);
    assert!(
        stdout.contains("Imagick::distortImage") && stdout.contains("stubs \u{00b7} 1"),
        "normally reached finally stub must report: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// `function_exists`/`method_exists` retain declaration shells so the probes answer
/// correctly, but their never-called bodies stay out of executable stub analysis.
#[test]
fn test_cli_scan_declaration_only_probe_bodies_are_not_executable_stubs() {
    let dir = make_cli_test_dir("elephc_cli_scan_declaration_probe_stubs");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction dead_probe_target(): void { $i = new Imagick(); $i->distortImage(0, [], false); }\nclass ProbeTarget { function dead(): void { $i = new Imagick(); $i->distortImage(0, [], false); } }\n$live = new Imagick();\necho function_exists('dead_probe_target') ? 'yes' : 'no';\necho method_exists('ProbeTarget', 'dead') ? 'yes' : 'no';\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(
        scanned.status.success(),
        "{}",
        String::from_utf8_lossy(&scanned.stderr)
    );
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        !stdout.contains("Imagick::distortImage"),
        "declaration-only probe bodies must not report stubs: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Declaration-only shells keep signatures but drop parameter defaults and dead trait
/// method bodies from executable stub analysis.
#[test]
fn test_cli_scan_declaration_only_traits_and_defaults_stay_inert() {
    let dir = make_cli_test_dir("elephc_cli_scan_trait_probe_defaults");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction default_probe($x = new Imagick()->distortImage(0, [], false)): void {}\ntrait ProbeTrait { public function live(): void {} public function dead(): void { $i = new Imagick(); $i->distortImage(0, [], false); } }\nclass UsesTrait { use ProbeTrait; }\n$u = new UsesTrait(); $u->live(); $live = new Imagick();\necho function_exists('default_probe') ? 'y' : 'n';\necho trait_exists('ProbeTrait') ? 'y' : 'n';\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(
        scanned.status.success(),
        "{}",
        String::from_utf8_lossy(&scanned.stderr)
    );
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        !stdout.contains("Imagick::distortImage"),
        "declaration-only defaults and dead trait methods must stay inert: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Package rows are rebuilt from the live program after reachability pruning, so a dead
/// use sharing a package with live code cannot keep a stale capability row.
#[test]
fn test_cli_scan_dead_package_rows_are_rebuilt_from_live_code() {
    let dir = make_cli_test_dir("elephc_cli_scan_live_package_rows");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction never_called(): void { $f = finfo_open(); }\npreg_match('/a/', 'a');\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("fileinfo"), "dead fileinfo must not survive a live shared package: {stdout}");
    assert!(!stdout.contains("libmagic"), "dead fileinfo must not demand libmagic: {stdout}");
    assert!(!stdout.contains("main.php:2"), "dead site must not be reported: {stdout}");
    assert!(stdout.contains("main.php:3"), "live preg_match must carry its own site: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Package call sites are rebuilt from the live program after reachability pruning, so a
/// dead call cannot steal the site of a live call to the same package.
#[test]
fn test_cli_scan_dead_package_sites_are_rebuilt_from_live_code() {
    let dir = make_cli_test_dir("elephc_cli_scan_live_package_sites");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction dead_curl(): void { curl_init(); }\npreg_match('/a/', 'a');\n$ch = curl_init('https://example.com');\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("main.php:2"), "dead site must not be reported: {stdout}");
    assert!(stdout.contains("main.php:4"), "live curl call must carry its own site: {stdout}");
    assert!(stdout.contains("managed package(s): curl"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Live package provenance is rebuilt from the name-resolved user program, so a namespace
/// function alias spelled like a curl builtin cannot steal the live call site.
#[test]
fn test_cli_scan_live_package_sites_resolve_namespace_function_aliases() {
    let dir = make_cli_test_dir("elephc_cli_scan_live_package_alias_site");
    fs::write(
        dir.join("main.php"),
        "<?php\nnamespace App;\nuse function strlen as curl_init;\nfunction alias_len(): int { return curl_init('abc'); }\necho alias_len();\n$ch = \\curl_init('https://example.com');\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("main.php:4"), "alias call is strlen, not curl: {stdout}");
    assert!(stdout.contains("main.php:6"), "live curl call must carry its own site: {stdout}");
    assert!(stdout.contains("managed package(s): curl"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Executable include bodies inside a false guard in a withheld file are not hoisted into
/// the live closure; declarations/context survive without contributing packages or stubs.
#[test]
fn test_cli_scan_withheld_false_wrapper_does_not_hoist_healthy_include() {
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_false_wrapper");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(dir.join("main.php"), "<?php\nrequire 'lib/a.php';\necho 1;\n").unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\nif (false) { require __DIR__ . '/healthy.php'; }\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/healthy.php"),
        "<?php\ncurl_init();\n$i = new Imagick(); $i->distortImage(0, [], false);\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken( {\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("curl"), "unreachable healthy include must not demand curl: {stdout}");
    assert!(!stdout.contains("Imagick::distortImage"), "unreachable healthy include must not report stubs: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A checker-error terminal reconciles explicit `--link` libraries into package findings
/// even though the checker produced no `CheckResult` for the final link plan.
#[test]
fn test_cli_scan_reconciles_link_libraries_at_a_checker_error_terminal() {
    let dir = make_cli_test_dir("elephc_cli_scan_checker_link_packages");
    fs::write(dir.join("main.php"), "<?php\n$undefined_function();\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "--link", "elephc_curl", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("blockers"), "{stdout}");
    assert!(stdout.contains("curl"), "{stdout}");
    assert!(stdout.contains("elephc native add curl"), "{stdout}");

    // A live surface-driven package finding also survives the checker-error terminal.
    fs::write(
        dir.join("live.php"),
        "<?php\n$ch = curl_init('https://example.com');\n$undefined_function();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "live.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("managed package(s): curl"), "{stdout}");
    assert!(stdout.contains("elephc native add curl"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Checker-error package detection also uses the resolved program, so a `use function`
/// alias requirement is reported like on the success terminal.
#[test]
fn test_cli_scan_checker_error_resolves_function_alias_requirements() {
    let dir = make_cli_test_dir("elephc_cli_scan_checker_alias_package");
    fs::write(
        dir.join("main.php"),
        "<?php\nuse function openssl_encrypt as enc;\n$data = 'x';\nenc($data, 'aes-128-cbc', str_repeat('k', 16));\nmissing_function();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("openssl-crypto"), "{stdout}");
    assert!(stdout.contains("elephc native add openssl-crypto"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A `use function` alias named like a builtin must not leave a pre-resolution false package
/// requirement at the checker-error terminal.
#[test]
fn test_cli_scan_checker_error_drops_alias_shadowed_package_requirement() {
    let dir = make_cli_test_dir("elephc_cli_scan_alias_shadow_curl");
    fs::write(
        dir.join("main.php"),
        "<?php\nuse function strlen as curl_init;\n$value = curl_init('abc');\nmissing_function();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("curl"), "alias resolves to strlen, not curl: {stdout}");
    assert!(!stdout.contains("elephc native add curl"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// User declarations shadow builtin names even when runtime features are derived from the
/// AST at a failure terminal.
#[test]
fn test_cli_scan_shadowed_builtin_does_not_add_failure_terminal_package() {
    let dir = make_cli_test_dir("elephc_cli_scan_shadowed_mb_ereg");
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction mb_ereg($pattern, $subject) { return 1; }\necho mb_ereg('a', 'a');\nfunction bad(): int { return 'x'; }\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("oniguruma"), "shadowed mb_ereg must not demand oniguruma: {stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// The checker-error terminal refreshes stub findings against name-resolved classes, so a
/// namespaced user class never matches a global builtin stub there.
#[test]
fn test_cli_scan_refreshes_namespaced_stubs_at_checker_error() {
    let dir = make_cli_test_dir("elephc_cli_scan_checker_namespace_stub");
    fs::write(
        dir.join("main.php"),
        "<?php\nnamespace Foo;\nclass CairoPdfSurface { public function x() { return 1; } }\n$x = new CairoPdfSurface();\n$y = new Missing();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("CairoPdfSurface"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// Sidecar success lines are deferred until every publication and collision check succeeds,
/// and `--quiet` suppresses them.
#[test]
fn test_cli_scan_sidecar_messages_are_final_and_quiet_aware() {
    let dir = make_cli_test_dir("elephc_cli_scan_sidecar_messages");
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    #[cfg(target_os = "macos")]
    {
        let collided = elephc_root_command(&dir)
            .args([
                "scan", "main.php", "--json", "report.json", "--html", "REPORT.JSON",
            ])
            .output()
            .expect("failed to run elephc scan");
        assert_eq!(collided.status.code(), Some(1));
        let stderr = String::from_utf8_lossy(&collided.stderr);
        assert!(!stderr.contains("scan report written"), "{stderr}");
    }
    let quiet = elephc_root_command(&dir)
        .args([
            "scan", "--quiet", "main.php", "--json", "report.json", "--html", "report.html",
        ])
        .output()
        .expect("failed to run elephc scan");
    let stderr = String::from_utf8_lossy(&quiet.stderr);
    assert!(!stderr.contains("scan report written"), "{stderr}");
    assert!(!stderr.contains("scan page written"), "{stderr}");
    assert!(dir.join("report.json").exists());
    assert!(dir.join("report.html").exists());

    let _ = fs::remove_dir_all(&dir);
}

/// Failure terminals derive mbregex/MIME runtime features from the program and INI
/// overrides just like the successful lowering path.
#[test]
fn test_cli_scan_derives_mbregex_and_mime_packages_at_failure_and_success_terminals() {
    let dir = make_cli_test_dir("elephc_cli_scan_mbregex_mime");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"helpers.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("helpers.php"),
        "<?php\nfunction helper_mb(): bool { return mb_ereg('a', 'ab'); }\n",
    )
    .unwrap();
    fs::write(
        dir.join("failure.php"),
        "<?php\nclass Holder { public array $items = [1]; }\nfunction source(Holder $h): array { return $h->items; }\nfunction a(): void { $h = new Holder(); $x = &source($h); echo count($x); }\nhelper_mb();\na();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "failure.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("oniguruma"),
        "the autoloaded mbregex capability must be added at the failure terminal: {stdout}"
    );
    assert!(stdout.contains("elephc native add oniguruma"), "{stdout}");

    // A fatal lowering terminal whose only package comes from the INI-driven runtime feature
    // set: no sweep or checker row names pcre2, so only reconcile_scan_packages can add it.
    fs::write(
        dir.join("failure_mime.php"),
        "<?php\n$key = $argv[1];\n$GLOBALS[$key] = 1;\necho mb_convert_encoding('x', 'UTF-8');\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "--ini",
            "mbstring.http_output_conv_mimetypes=^application/json$",
            "failure_mime.php",
        ])
        .output()
        .expect("failed to run elephc scan failure mime");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("Dynamic $GLOBALS keys are not supported"),
        "fixture must reach the fatal lowering terminal: {stdout}"
    );
    assert!(
        stdout.contains("pcre2"),
        "the INI MIME runtime feature must add pcre2 at a lowering terminal: {stdout}"
    );
    assert!(stdout.contains("elephc native add pcre2"), "{stdout}");

    fs::write(
        dir.join("success.php"),
        "<?php\necho mb_convert_encoding('x', 'UTF-8');\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "--ini",
            "mbstring.http_output_conv_mimetypes=^application/json$",
            "success.php",
        ])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("pcre2"), "INI MIME provider must be reported: {stdout}");
    assert!(stdout.contains("elephc native add pcre2"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A lowering-refusal terminal still reconciles package findings against the pruned
/// libraries and statically derived runtime features (so a live `preg_match` keeps pcre2).
#[test]
fn test_cli_scan_keeps_runtime_feature_packages_at_a_lowering_terminal() {
    let dir = make_cli_test_dir("elephc_cli_scan_lowering_packages");
    fs::write(
        dir.join("main.php"),
        "<?php\nclass Holder { public array $items = [1]; }\nfunction source(Holder $h): array { return $h->items; }\nfunction a(): void { $h = new Holder(); $x = &source($h); echo count($x); }\npreg_match('/a/', 'ab');\na();\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("pcre2"), "{stdout}");
    assert!(stdout.contains("elephc native add pcre2"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A lowering refusal terminal still refreshes package sites, autoload provenance and stub
/// reachability from the live pruned program, matching the success and checker-error terminals.
#[test]
fn test_cli_scan_lowering_terminal_refreshes_stubs_and_package_provenance() {
    let dir = make_cli_test_dir("elephc_cli_scan_lowering_refresh");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"vendor.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor.php"),
        "<?php\n$data = 'x';\nopenssl_encrypt($data, 'aes-128-cbc', str_repeat('k', 16));\n",
    )
    .unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nnamespace App;\nuse function strlen as curl_init;\nclass Holder { public array $items = [1]; }\nfunction source(Holder $h): array { return $h->items; }\nfunction a(): void { $h = new Holder(); $x = &\\App\\source($h); echo count($x); }\nfunction never_called(): void { $i = new \\Imagick(); $i->distortImage(0, [0, 0], false); }\nfunction alias_len(): int { return curl_init('abc'); }\necho alias_len();\n$ch = \\curl_init('https://example.com');\na();\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "main.php"])
        .output()
        .expect("failed to run elephc scan at lowering terminal");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("Unsupported reference assignment") && stdout.contains("blockers \u{00b7} 1"),
        "fixture must reach the lowering refusal terminal: {stdout}"
    );
    assert!(
        !stdout.contains("distortImage") && !stdout.contains("stub["),
        "dead stub must not survive a lowering terminal: {stdout}"
    );
    assert!(
        !stdout.contains("main.php:8"),
        "the strlen alias site must not be attributed to curl: {stdout}"
    );
    assert!(
        stdout.contains("main.php:10") && stdout.contains("managed package(s): curl"),
        "the live curl call must carry its resolved site: {stdout}"
    );
    assert!(
        stdout.contains("openssl-crypto") && stdout.contains("package[autoload]"),
        "autoloaded vendor package must keep provenance on a lowering terminal: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Per-function EIR lowering refusals become findings instead of aborting the scan:
/// two functions each carrying an unsupported reference binding report both sites.
#[test]
fn test_cli_scan_isolates_per_function_lowering_refusals() {
    let dir = make_cli_test_dir("elephc_cli_scan_lowering");
    fs::write(
        dir.join("app.php"),
        "<?php\nclass Holder { public array $items = [1]; }\nfunction source(Holder $h): array { return $h->items; }\nfunction a(): void { $h = new Holder(); $x = &source($h); echo count($x); }\nfunction b(): void { $h = new Holder(); $y = &source($h); echo count($y); }\na();\nb();\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "app.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(scanned.status.code(), Some(2), "lowering refusals fail the scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("blockers \u{00b7} 2"), "{stdout}");
    assert!(stdout.contains(":4:41]: Unsupported reference assignment"), "{stdout}");
    assert!(stdout.contains(":5:41]: Unsupported reference assignment"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}

/// A scan writes the self-contained HTML page on request: the same payload, inline,
/// with no external asset and no placeholder left behind.
#[test]
fn test_cli_scan_writes_the_self_contained_html_page() {
    let dir = make_cli_test_dir("elephc_cli_scan_html");
    fs::write(
        dir.join("app.php"),
        "<?php\nfunction fetch_page(string $url) { $h = curl_init($url); return curl_exec($h); }\necho fetch_page('https://elephc.dev/');\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "app.php", "--html", "report.html"])
        .output()
        .expect("failed to run elephc scan --html");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let page = fs::read_to_string(dir.join("report.html")).expect("the page must exist");
    assert!(page.starts_with("<!doctype html>"), "{page:.200}");
    assert!(page.contains("\"schema_version\":1"), "the payload is embedded");
    assert!(page.contains("curl_* requires the managed package(s): curl"));
    assert!(!page.contains("__SCAN_DATA__"), "the placeholder must be replaced");
    // Source lines in the embedded payload may legitimately contain URLs; what the
    // page must never do is FETCH anything.
    assert!(!page.contains("src=\"http"), "the page must load no external script/image");
    assert!(!page.contains("href=\"http"), "the page must load no external stylesheet");

    let _ = fs::remove_dir_all(&dir);
}

/// A scan turns the checker's bundled refusals into blocker findings and exits with the
/// `--fail-on` code instead of the compiler's fail-fast exit 1.
#[test]
fn test_cli_scan_reports_the_checker_bundle_and_exits_by_threshold() {
    let dir = make_cli_test_dir("elephc_cli_scan_bundle");
    fs::write(
        dir.join("app.php"),
        "<?php function a(): int { return \"x\"; }\nfunction b(): string { return 1; }\necho a();\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "app.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(!scanned.status.success(), "blockers must fail the scan");
    assert_eq!(scanned.status.code(), Some(2), "exit 2 under --fail-on=blocking");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("blockers \u{00b7}"), "{stdout}");
    assert!(stdout.contains("Function 'a' return type expects int, got string"), "{stdout}");
    assert!(stdout.contains("Function 'b' return type expects string, got int"), "{stdout}");
    assert!(stdout.contains("exit 2 (--fail-on=blocking)"), "{stdout}");
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(!stderr.contains("error["), "findings replace the stderr dump: {stderr}");

    let _ = fs::remove_dir_all(&dir);
}

/// A lowering refusal for a conditional `global` on a by-reference variable is reported as a
/// scan blocker rather than escaping as a compiler error.
#[test]
fn test_cli_scan_reports_conditional_global_by_reference_refusal() {
    let dir = make_cli_test_dir("elephc_cli_scan_conditional_global_ref");
    let cases = [
        (
            "param.php",
            "<?php\nfunction f(&$x, $flag) { if ($flag) { global $x; } return $x; }\n$g = 1;\necho f($g, true);\n",
        ),
        (
            "alias.php",
            "<?php\nfunction f($flag) { $y = 'local'; $x =& $y; if ($flag) { global $x; } $x = 'changed'; echo \"$y:$x\\n\"; }\n$g = 'top'; f(false); f(true);\n",
        ),
        (
            "foreach.php",
            "<?php\nfunction f($flag, $items) { foreach ($items as &$x) {} if ($flag) { global $x; } }\n$g = [1]; f(true, $g);\n",
        ),
        (
            "closure.php",
            "<?php\nfunction f($flag) { if ($flag) { global $x; } $g = function () use (&$x) { $x = 1; }; $g(); return $x; }\n$x = 5;\necho f(true), ' ', $x;\n",
        ),
    ];
    for (name, source) in cases {
        fs::write(dir.join(name), source).unwrap();
        let scanned = elephc_root_command(&dir)
            .args(["scan", name])
            .output()
            .expect("failed to run elephc scan");
        assert_eq!(scanned.status.code(), Some(2), "{name}");
        let stdout = String::from_utf8_lossy(&scanned.stdout);
        assert!(
            stdout.contains(
                "Conditional global declaration for by-reference variable $x is not supported"
            ),
            "{name}: {stdout}"
        );
        assert!(stdout.contains("blockers \u{00b7}"), "{name}: {stdout}");
    }

    let _ = fs::remove_dir_all(&dir);
}

/// A tracked reflection argument array spread into a builtin invoke is expanded before
/// lowering and must scan without panicking; empty arrays are a clean catchable error program.
#[test]
fn test_cli_scan_handles_tracked_reflection_spread() {
    let dir = make_cli_test_dir("elephc_cli_scan_reflection_spread");
    fs::write(
        dir.join("main.php"),
        "<?php\n$f = new ReflectionFunction('strlen');\n$args = [];\ntry { var_dump($f->invoke(...$args)); } catch (ArgumentCountError $e) { echo 'caught'; }\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert_eq!(
        scanned.status.code(),
        Some(0),
        "stdout={} stderr={}",
        String::from_utf8_lossy(&scanned.stdout),
        String::from_utf8_lossy(&scanned.stderr)
    );
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("0 blockers") && stdout.contains("exit 0"),
        "{stdout}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// An `#[Export]` function is a behavioral root for package reconciliation, so its package
/// site survives even when no source call reaches it.
#[test]
fn test_cli_scan_keeps_exported_function_package_site() {
    let dir = make_cli_test_dir("elephc_cli_scan_export_package_site");
    fs::write(
        dir.join("main.php"),
        "<?php\n#[Export]\nfunction exported_probe(): void { finfo_open(); }\necho 1;\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("fileinfo") && stdout.contains("libmagic"),
        "exported function package must survive refresh: {stdout}"
    );
    assert!(
        stdout.contains("main.php:3") || stdout.contains("main.php:2"),
        "exported package site must be attributed: {stdout}"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// With a `composer.json`, a capability used only by dead entry code must not become an
/// `autoload`-labeled vendor row, and a forced `--with-*` row must survive reconciliation with
/// its own symbol and packages intact.
#[test]
fn test_cli_scan_composer_dead_entry_never_demands_vendor_rows_and_keeps_forced_rows() {
    let dir = make_cli_test_dir("elephc_cli_scan_composer_dead_entry");
    fs::write(dir.join("composer.json"), r#"{"autoload":{"files":["v.php"]}}"#).unwrap();
    fs::write(dir.join("v.php"), "<?php\necho 1;\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nfunction never_called(): void { finfo_open(); }\necho 1;\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("package["), "dead entry code must not demand packages: {stdout}");
    assert!(!stdout.contains("package[autoload]"), "no vendor row without a live autoloaded use: {stdout}");

    let forced = elephc_root_command(&dir)
        .args(["scan", "--with-fileinfo", "main.php"])
        .output()
        .expect("failed to run forced elephc scan");
    assert!(forced.status.success(), "{}", String::from_utf8_lossy(&forced.stderr));
    let stdout = String::from_utf8_lossy(&forced.stdout);
    assert!(stdout.contains("--with-fileinfo"), "forced row keeps its symbol: {stdout}");
    assert!(stdout.contains("libmagic") && stdout.contains("pcre2"), "forced row keeps its packages: {stdout}");
    assert!(stdout.contains("Result: 1 package"), "forced row must not be dropped or merged away: {stdout}");
    assert!(!stdout.contains("package[autoload]"), "no spurious vendor row: {stdout}");

    // A live autoloaded use still produces a vendor-attributed row, while dead entry code
    // that no prelude callback hazard resurrects stays out.
    fs::write(dir.join("v.php"), "<?php\nopenssl_encrypt('x', 'aes-128-cbc', str_repeat('k', 16));\n").unwrap();
    let live = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run live elephc scan");
    let stdout = String::from_utf8_lossy(&live.stdout);
    assert!(stdout.contains("package[autoload]") && stdout.contains("openssl-crypto"), "live vendor use reports: {stdout}");
    assert!(stdout.contains("openssl_encrypt requires"), "vendor row keeps its symbol: {stdout}");
    assert!(!stdout.contains("libmagic"), "dead entry capability stays out: {stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// A checker-error terminal keeps a declaration-only extern probe link-inert, matching the
/// success terminal.
#[test]
fn test_cli_scan_checker_error_keeps_extern_probe_link_inert() {
    let dir = make_cli_test_dir("elephc_cli_scan_extern_probe_checker_error");
    fs::write(
        dir.join("main.php"),
        "<?php\nextern \"elephc_curl\" { function probe_only(): int; }\nvar_dump(function_exists('probe_only'));\nfunction bad(): int { return \"x\"; }\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to run elephc scan at checker terminal");
    assert_eq!(scanned.status.code(), Some(2), "{}", String::from_utf8_lossy(&scanned.stdout));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Function 'bad' return type expects int, got string"), "{stdout}");
    assert!(!stdout.contains("package["), "declaration-only extern probe must not pin curl: {stdout}");
    assert!(!stdout.contains("curl"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// Verifies read-only native commands preserve their captured stdout and health exit status.
#[test]
fn test_cli_native_read_only_commands_map_output_and_status() {
    let dir = make_cli_test_dir("elephc_cli_native_read_only");
    let cache = dir.join("native-cache-must-not-exist");

    let list = elephc_root_command(&dir)
        .args(["native", "list"])
        .env("ELEPHC_NATIVE_CACHE", &cache)
        .output()
        .expect("failed to run elephc native list");
    assert!(list.status.success(), "empty native list should succeed");
    assert!(
        String::from_utf8_lossy(&list.stdout).contains("no native dependencies"),
        "unexpected list output: {}",
        String::from_utf8_lossy(&list.stdout)
    );

    let doctor = elephc_root_command(&dir)
        .args(["native", "doctor"])
        .env("ELEPHC_NATIVE_CACHE", &cache)
        .output()
        .expect("failed to run elephc native doctor");
    assert!(!doctor.status.success(), "doctor without a project should be unhealthy");
    assert!(
        String::from_utf8_lossy(&doctor.stdout).contains("summary: unhealthy")
            && String::from_utf8_lossy(&doctor.stdout).contains("cache size:")
            && String::from_utf8_lossy(&doctor.stdout).contains("stale staging summary:"),
        "unexpected doctor output: {}",
        String::from_utf8_lossy(&doctor.stdout)
    );
    assert!(!cache.exists(), "read-only commands must not create the native cache");
}

/// Verifies explicit pruning is a successful no-op when no global native cache exists.
#[test]
fn test_cli_native_prune_empty_cache_is_noop() {
    let dir = make_cli_test_dir("elephc_cli_native_prune_empty");
    let cache = dir.join("native-cache-must-not-exist");
    let prune = elephc_root_command(&dir)
        .args(["native", "prune"])
        .env("ELEPHC_NATIVE_CACHE", &cache)
        .output()
        .expect("failed to run elephc native prune");
    assert!(prune.status.success(), "empty-cache prune should succeed");
    assert!(
        String::from_utf8_lossy(&prune.stdout).contains("removed stale artifacts: 0"),
        "unexpected prune output: {}",
        String::from_utf8_lossy(&prune.stdout)
    );
    assert!(!cache.exists(), "empty-cache prune must not create cache state");
}

/// Verifies non-link output modes never require or create a managed native cache.
#[test]
fn test_cli_regex_non_link_modes_skip_native_resolution() {
    for mode in ["--check", "--emit-ir", "--emit-asm"] {
        let dir = make_cli_test_dir("elephc_cli_regex_non_link");
        let cache = dir.join("native-cache-must-not-exist");
        let php_path = dir.join("main.php");
        fs::write(&php_path, "<?php echo preg_match('/a/', 'a');").unwrap();

        let output = elephc_cli_command(&dir)
            .arg(mode)
            .arg(&php_path)
            .env("ELEPHC_NATIVE_CACHE", &cache)
            .output()
            .unwrap_or_else(|error| panic!("failed to run elephc {mode}: {error}"));
        assert!(
            output.status.success(),
            "elephc {mode} unexpectedly required native PCRE2: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        assert!(
            !cache.exists(),
            "elephc {mode} must not create the managed native cache"
        );
    }
}

/// Verifies a final regex link without a project fails with the frozen recovery command.
#[test]
fn test_cli_regex_final_link_requires_managed_pcre2_project() {
    let dir = make_cli_test_dir("elephc_cli_regex_requires_native");
    let cache = dir.join("native-cache-must-not-exist");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo preg_match('/a/', 'a');").unwrap();

    let output = elephc_cli_command(&dir)
        .arg(&php_path)
        .env("ELEPHC_NATIVE_CACHE", &cache)
        .output()
        .expect("failed to run final-link regex compilation");
    assert!(!output.status.success(), "regex link without a project must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("regex support requires managed native package pcre2"),
        "unexpected missing-project diagnostic: {stderr}"
    );
    assert!(stderr.contains("project: not found"), "missing project context: {stderr}");
    assert!(
        stderr.contains("recovery: cd --") && stderr.contains("elephc native add pcre2"),
        "missing copy-paste recovery command: {stderr}"
    );
    assert!(!cache.exists(), "failed compilation must not create the native cache");
}

/// Verifies a final `--with-curl` link without a project fails with the same recovery
/// style as PCRE2. The compiled program itself never calls a `curl_*` function — the
/// explicit `--with-curl` flag is what forces `elephc_curl` into the plan here, exercising
/// that override path directly rather than source-based detection — but planning it must
/// still emit the `curl` native requirement and never fall back to a system `-lcurl`.
#[test]
fn test_cli_with_curl_final_link_requires_managed_curl_project() {
    let dir = make_cli_test_dir("elephc_cli_curl_requires_native");
    let cache = dir.join("native-cache-must-not-exist");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1;").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--with-curl")
        .arg(&php_path)
        .env("ELEPHC_NATIVE_CACHE", &cache)
        .output()
        .expect("failed to run --with-curl compilation");
    assert!(!output.status.success(), "--with-curl link without a project must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("curl support requires managed native package curl"),
        "unexpected missing-project diagnostic: {stderr}"
    );
    assert!(stderr.contains("project: not found"), "missing project context: {stderr}");
    assert!(
        stderr.contains("recovery: cd --") && stderr.contains("elephc native add curl"),
        "missing copy-paste recovery command: {stderr}"
    );
    assert!(!cache.exists(), "failed compilation must not create the native cache");
}

/// Verifies a final `--with-xml` link without a project fails with the same managed-package
/// recovery style as curl and PCRE2. The compiled program itself never names the xml
/// surface — the explicit `--with-xml` flag is what forces `elephc_xml` into the plan here —
/// but planning it must still emit the `libxml2` native requirement (the bridge's parser IS
/// the managed libxml2, reached through the catalog's shim) and never fall back to a system
/// `-lxml2`. The assertion matches the package half of the diagnostic only, so it holds for
/// whichever feature label the resolver prints in front of it.
#[test]
fn test_cli_with_xml_final_link_requires_managed_libxml2_project() {
    let dir = make_cli_test_dir("elephc_cli_xml_requires_native");
    let cache = dir.join("native-cache-must-not-exist");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1;").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--with-xml")
        .arg(&php_path)
        .env("ELEPHC_NATIVE_CACHE", &cache)
        .output()
        .expect("failed to run --with-xml compilation");
    assert!(!output.status.success(), "--with-xml link without a project must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("support requires managed native package libxml2"),
        "unexpected missing-project diagnostic: {stderr}"
    );
    assert!(stderr.contains("project: not found"), "missing project context: {stderr}");
    assert!(
        stderr.contains("recovery: cd --") && stderr.contains("elephc native add libxml2"),
        "missing copy-paste recovery command: {stderr}"
    );
    assert!(
        !stderr.contains("-lxml2") && !stderr.contains("required Elephc bridge"),
        "the managed-package diagnostic must fire before any link attempt: {stderr}"
    );
    assert!(!cache.exists(), "failed compilation must not create the native cache");
}

/// Verifies a final `--with-tidy` link without a project fails closed with the
/// managed-`libtidy` recovery. The source never names a tidy symbol; the explicit
/// flag forces `elephc_tidy` into the plan, which must emit the `libtidy` native
/// requirement and never fall back to a system `-ltidy`.
#[test]
fn test_cli_with_tidy_final_link_requires_managed_libtidy_project() {
    let dir = make_cli_test_dir("elephc_cli_tidy_requires_native");
    let cache = dir.join("native-cache-must-not-exist");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1;").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--with-tidy")
        .arg(&php_path)
        .env("ELEPHC_NATIVE_CACHE", &cache)
        .output()
        .expect("failed to run --with-tidy compilation");
    assert!(!output.status.success(), "--with-tidy link without a project must fail");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("tidy support requires managed native package libtidy"),
        "unexpected missing-project diagnostic: {stderr}"
    );
    assert!(stderr.contains("project: not found"), "missing project context: {stderr}");
    assert!(
        stderr.contains("recovery: cd --") && stderr.contains("elephc native add libtidy"),
        "missing copy-paste recovery command: {stderr}"
    );
    assert!(
        !stderr.contains("-ltidy") && !stderr.contains("required Elephc bridge"),
        "the managed-package diagnostic must fire before any link attempt: {stderr}"
    );
    assert!(!cache.exists(), "failed compilation must not create the native cache");
}

/// Verifies `--check` stops after type-checking and produces "Checked" output
/// without emitting any assembly (.s), object (.o), or binary files.
#[test]
fn test_cli_check_stops_after_typecheck() {
    let dir = make_cli_test_dir("elephc_cli_check");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
echo "ok";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--check")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --check");

    assert!(
        output.status.success(),
        "elephc build --check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Checked"),
        "expected --check success output, got stdout={}",
        String::from_utf8_lossy(&output.stdout)
    );
    assert!(
        !dir.join("main.s").exists(),
        "--check should not emit assembly files"
    );
    assert!(
        !dir.join("main.o").exists(),
        "--check should not emit object files"
    );
    assert!(
        !dir.join("main").exists(),
        "--check should not emit binaries"
    );
}

/// Verifies `--emit-asm` writes a .s assembly file containing the `_main` label
/// but does NOT produce object or binary files.
#[test]
fn test_cli_emit_asm_writes_assembly_only() {
    let dir = make_cli_test_dir("elephc_cli_emit_asm");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
echo "ok";
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--emit-asm")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --emit-asm");

    assert!(
        output.status.success(),
        "elephc build --emit-asm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        String::from_utf8_lossy(&output.stdout).contains("Emitted assembly"),
        "expected --emit-asm success output, got stdout={}",
        String::from_utf8_lossy(&output.stdout)
    );

    let asm_path = dir.join("main.s");
    assert!(asm_path.exists(), "--emit-asm should write the .s file");
    let asm = fs::read_to_string(&asm_path).expect("failed to read emitted assembly");
    assert!(
        asm.contains("_main"),
        "expected emitted assembly to contain the program entry label"
    );
    assert!(
        !dir.join("main.o").exists(),
        "--emit-asm should not emit object files"
    );
    assert!(
        !dir.join("main").exists(),
        "--emit-asm should not emit binaries"
    );
}

/// The teardown calls in main's epilogue must run on an aligned stack (x86_64).
///
/// System V AMD64 wants `rsp` 16-byte aligned AT the call. After `leave`, `rsp`
/// holds its entry value — already 8 past alignment — so every call emitted
/// after the frame restore is off by 8. The hand-written runtime helpers
/// tolerate that; compiled Rust does not, because an aligned SSE store to a
/// stack temporary faults.
///
/// It cost a CI shard on linux-x86_64 alone: `main` ran, printed its output, and
/// died in the profiler's exit dump — the last call before the exit syscall and
/// the first one made of Rust. AArch64 keeps `sp` aligned by construction, so
/// the same commit was green there and the failure looked like a profiler bug
/// for an afternoon.
///
/// Read from the assembly because that is where the property lives, and because
/// this host cannot execute the architecture that has it.
#[test]
fn test_cli_x86_64_epilogue_aligns_before_its_teardown_calls() {
    let dir = make_cli_test_dir("elephc_cli_x86_epilogue_align");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php\nfunction f(int $n): int { return $n + 1; }\necho f(1);\n").unwrap();

    let output = elephc_cli_command(&dir)
        .args(["--with-monitoring", "--target", "linux-x86_64", "--emit-asm"])
        .arg(&php_path)
        .output()
        .expect("failed to emit x86_64 assembly");
    assert!(
        output.status.success(),
        "cross-target --emit-asm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let asm = fs::read_to_string(dir.join("main.s")).expect("expected target assembly output");
    let lines: Vec<&str> = asm.lines().map(str::trim).collect();

    // Anchor on the teardown calls themselves, walk BACK to the frame restore
    // that precedes them, and require the realignment in between. Scanning
    // forward from `leave` and stopping at the first alignment was the version
    // that asserted nothing at all — it never reached a call.
    let teardown = lines
        .iter()
        .position(|line| line.starts_with("call elephc_probe_dump")
            || line.starts_with("call elephc_instr_dump"))
        .expect("a monitored build must emit its exit dump");
    let restore = lines[..teardown]
        .iter()
        .rposition(|line| *line == "leave")
        .expect("the exit dump follows main's frame restore");
    let between = &lines[restore + 1..teardown];
    assert!(
        between.iter().any(|line| line.starts_with("and rsp, -16")),
        "`{}` is called after `leave` with no realignment between them, so it \
         runs 8 bytes off the alignment the ABI promises it. Between:\n{}",
        lines[teardown],
        between.join("\n")
    );
    assert!(
        !between.iter().any(|line| line.starts_with("call ")),
        "nothing may be called between the frame restore and the realignment"
    );
}

/// Verifies cross-target `--emit-asm` stops before preparing a host-incompatible runtime object.
#[test]
fn test_cli_emit_asm_does_not_require_target_assembler() {
    let dir = make_cli_test_dir("elephc_cli_emit_cross_target_asm");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 'cross-target';").unwrap();

    let target = if cfg!(all(target_os = "linux", target_arch = "x86_64")) {
        "linux-aarch64"
    } else {
        "linux-x86_64"
    };
    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg(target)
        .arg("--emit-asm")
        .arg("--timings")
        .arg(&php_path)
        .output()
        .expect("failed to run cross-target elephc CLI with --emit-asm");

    assert!(
        output.status.success(),
        "cross-target elephc build --emit-asm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Writing assembly"),
        "emit-asm should report its final output phase: {stderr}"
    );
    for skipped_phase in [
        "Preparing runtime object",
        "Assembling object file",
        "Linking native output",
        "Runtime cache:",
    ] {
        assert!(
            !stderr.contains(skipped_phase),
            "emit-asm unexpectedly reported `{skipped_phase}`: {stderr}"
        );
    }
    assert!(dir.join("main.s").exists(), "expected target assembly output");
    assert!(
        !dir.join("main.o").exists() && !dir.join("main").exists(),
        "cross-target --emit-asm must not assemble or link"
    );
    let runtime_cache = dir.join("cache-root").join("elephc");
    assert!(
        !runtime_cache.exists(),
        "cross-target --emit-asm must not prepare a runtime object cache at {}",
        runtime_cache.display()
    );
}

/// Verifies plain `--web` assembly keeps the compact auto-start core while
/// pruning public session APIs and callable-handler machinery that user code
/// does not reference.
#[test]
fn test_cli_web_prunes_unused_session_surface_from_assembly() {
    let dir = make_cli_test_dir("elephc_cli_web_pruned_prelude");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 'ok';").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--web")
        .arg(&php_path)
        .output()
        .expect("failed to compile pruned web program");
    assert!(
        output.status.success(),
        "elephc build --web failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let asm = fs::read_to_string(dir.join("main.s")).expect("failed to read web assembly");
    assert!(
        asm.contains("_fn__u__u_elephc_u_session_u_start_u_core"),
        "plain web assembly must retain the auto-start session core"
    );
    assert!(
        !asm.contains(".globl _fn_session_u_start\n"),
        "plain web assembly must not emit the public option-heavy session_start wrapper"
    );
    assert!(
        !asm.contains("_fn_session_u_set_u_save_u_handler"),
        "plain web assembly must not emit session_set_save_handler"
    );
    assert!(
        !asm.contains("__ElephcCallableSessionHandler"),
        "plain web assembly must not emit legacy callable-handler dispatch"
    );
}

/// Verifies compile-time web isolation selects one bridge symbol and leaves the default
/// assembly byte-identical to an explicit `worker` selection.
#[test]
fn test_cli_web_isolation_selects_entry_symbol_at_compile_time() {
    let dir = make_cli_test_dir("elephc_cli_web_isolation_symbols");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 'ok';").unwrap();

    let compile = |flags: &[&str]| {
        let output = elephc_cli_command(&dir)
            .args(flags)
            .arg(&php_path)
            .output()
            .expect("failed to compile web-isolation fixture");
        assert!(
            output.status.success(),
            "web-isolation compile failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        fs::read_to_string(dir.join("main.s")).expect("failed to read web-isolation assembly")
    };

    let default_worker = compile(&["--web"]);
    let explicit_worker = compile(&["--web", "--web-isolation=worker"]);
    assert_eq!(
        default_worker, explicit_worker,
        "plain --web must emit exactly the explicit worker entry path"
    );
    assert!(default_worker.contains("elephc_web_run"));
    assert!(!default_worker.contains("elephc_web_run_pool"));
    assert!(!default_worker.contains("elephc_web_run_request"));

    let pool = compile(&["--web", "--web-isolation=pool"]);
    assert!(pool.contains("elephc_web_run_pool"));
    assert!(!pool.contains("elephc_web_run_request"));

    let request = compile(&["--web", "--web-isolation=request"]);
    assert!(request.contains("elephc_web_run_request"));
    assert!(!request.contains("elephc_web_run_pool"));
}

/// Verifies the x86_64 web bridge reaches the handler and the application callbacks through
/// entries that preserve rbx and r12-r15: an optimized bridge keeps its worker loop state in
/// them across the handler call, and the worker died after its first request.
#[test]
fn test_cli_web_x86_64_bridge_calls_preserve_callee_saved_registers() {
    let dir = make_cli_test_dir("elephc_cli_web_x86_rust_entries");
    let php_path = dir.join("main.php");
    // `--web` refuses `--emit-asm`, so this is a full build. `main.s` is written before the
    // assembler runs, which is as far as a host without an x86_64 toolchain gets.
    let compile = |source: &str, flags: &[&str]| {
        fs::write(&php_path, source).unwrap();
        let _ = fs::remove_file(dir.join("main.s"));
        let output = elephc_cli_command(&dir)
            .args(["--target", "linux-x86_64"])
            .args(flags)
            .arg(&php_path)
            .output()
            .expect("failed to compile web entry fixture");
        fs::read_to_string(dir.join("main.s")).unwrap_or_else(|_| {
            panic!("web entry compile wrote no assembly: {}", String::from_utf8_lossy(&output.stderr))
        })
    };
    let preserving_entry = |asm: &str, body: &str| {
        let entry = format!(
            "{body}_rust_entry:\n    push rbx\n    push r12\n    push r13\n    push r14\n    push r15\n    call {body}\n    pop r15\n    pop r14\n    pop r13\n    pop r12\n    pop rbx\n    ret\n"
        );
        assert!(asm.contains(&entry), "missing the preserving entry for {body}");
    };

    let worker = compile("<?php echo 'ok';", &["--web"]);
    preserving_entry(&worker, "_elephc_web_handler");
    assert!(worker.contains("lea rdx, [rip + _elephc_web_handler_rust_entry]"), "the worker bridge must get the entry");

    let application = compile(
        r#"<?php
final class App implements Elephc\Web\WorkerApplication {
    public function handle(Elephc\Web\Request $request): void { echo 'ok'; }
    public function shutdown(): void {}
}
Elephc\Web\Worker::register(new App());
"#,
        &["--web", "--web-lifecycle=application"],
    );
    for body in [
        "_elephc_web_handler",
        "_fn__u__u_elephc_u_web_u_application_u_ready",
        "_fn__u__u_elephc_u_web_u_application_u_request",
        "_fn__u__u_elephc_u_web_u_application_u_shutdown",
    ] {
        preserving_entry(&application, body);
        assert!(application.contains(&format!(".quad {body}_rust_entry")), "the callback table must hold the entry for {body}");
    }
}

/// Verifies web-isolation is rejected without web mode and reports invalid model names.
#[test]
fn test_cli_web_isolation_validation_errors_are_focused() {
    let dir = make_cli_test_dir("elephc_cli_web_isolation_errors");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 'ok';").unwrap();

    let without_web = elephc_cli_command(&dir)
        .arg("--web-isolation=pool")
        .arg(&php_path)
        .output()
        .expect("failed to run web-isolation validation fixture");
    assert!(!without_web.status.success());
    assert!(
        String::from_utf8_lossy(&without_web.stderr).contains("--web-isolation requires --web"),
        "unexpected missing-web diagnostic: {}",
        String::from_utf8_lossy(&without_web.stderr)
    );

    let invalid = elephc_cli_command(&dir)
        .args(["--web", "--web-isolation=banana"])
        .arg(&php_path)
        .output()
        .expect("failed to run invalid web-isolation fixture");
    assert!(!invalid.status.success());
    assert!(
        String::from_utf8_lossy(&invalid.stderr)
            .contains("expected worker|pool|request"),
        "unexpected invalid-mode diagnostic: {}",
        String::from_utf8_lossy(&invalid.stderr)
    );
}

/// Verifies `--with-pdo` roots the complete injected PDO group even without source-level PDO use.
#[test]
fn test_with_pdo_keeps_unreferenced_pdo_function() {
    let dir = make_cli_test_dir("elephc_cli_with_pdo_reachability");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 'ok';").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--with-pdo")
        .arg("--emit-asm")
        .arg(&php_path)
        .output()
        .expect("failed to compile forced PDO assembly");
    assert!(
        output.status.success(),
        "elephc build --with-pdo --emit-asm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let asm = fs::read_to_string(dir.join("main.s")).expect("failed to read PDO assembly");
    let symbol = elephc::names::function_symbol("pdo_drivers");
    assert!(
        asm.contains(&format!(".globl {symbol}\n")),
        "--with-pdo must keep unreferenced PDO declarations"
    );
}

/// Verifies `--with-ffi` roots the injected FFI prelude without source-level FFI use.
#[test]
fn test_with_ffi_keeps_unreferenced_ffi_surface() {
    let dir = make_cli_test_dir("elephc_cli_with_ffi_reachability");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 'ok';").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--with-ffi")
        .arg("--emit-asm")
        .arg(&php_path)
        .output()
        .expect("failed to compile forced FFI assembly");
    assert!(
        output.status.success(),
        "elephc --with-ffi --emit-asm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let asm = fs::read_to_string(dir.join("main.s")).expect("failed to read FFI assembly");
    assert!(
        asm.contains("FFI::__elephc_wrap"),
        "--with-ffi must keep unreferenced FFI declarations"
    );
}

/// Verifies `--with-crypto` force-links the bridge without force-injecting the hash prelude.
#[test]
fn test_with_crypto_does_not_force_hash_prelude() {
    let dir = make_cli_test_dir("elephc_cli_with_crypto_reachability");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 'ok';").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--with-crypto")
        .arg("--emit-asm")
        .arg(&php_path)
        .output()
        .expect("failed to compile forced crypto assembly");
    assert!(
        output.status.success(),
        "elephc build --with-crypto --emit-asm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let asm = fs::read_to_string(dir.join("main.s")).expect("failed to read crypto assembly");
    let hash_init = elephc::names::function_symbol("hash_init");
    assert!(
        !asm.contains(&format!(".globl {hash_init}\n")),
        "--with-crypto must not inject the source-level hash prelude"
    );
}

/// Verifies `--with-eval` keeps user declarations available to opaque runtime source.
#[test]
fn test_with_eval_keeps_unreferenced_user_declaration() {
    let dir = make_cli_test_dir("elephc_cli_with_eval_reachability");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        "<?php function runtime_only(): string { return 'eval'; } echo 'ok';",
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--with-eval")
        .arg("--emit-asm")
        .arg(&php_path)
        .output()
        .expect("failed to compile forced eval assembly");
    assert!(
        output.status.success(),
        "elephc build --with-eval --emit-asm failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let asm = fs::read_to_string(dir.join("main.s")).expect("failed to read eval assembly");
    let symbol = elephc::names::function_symbol("runtime_only");
    assert!(
        asm.contains(&format!(".globl {symbol}\n")),
        "--with-eval must keep unreferenced user declarations"
    );
}

/// Verifies repeated boxed-Mixed callable sites reuse module-wide descriptor
/// wrappers instead of regenerating the full candidate set in every function.
#[test]
fn test_cli_runtime_callable_descriptors_are_shared_across_call_sites() {
    let dir = make_cli_test_dir("elephc_cli_callable_descriptor_dedup");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
class InvokableTarget { public function __invoke(int $value): int { return $value + 1; } }
function first(mixed $callback): mixed { return call_user_func($callback, 1); }
function second(mixed $callback): mixed { return call_user_func($callback, 2); }
function plus_one(int $value): int { return $value + 1; }
echo first('plus_one');
echo second('plus_one');
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg(&php_path)
        .output()
        .expect("failed to compile callable dedup fixture");
    assert!(
        output.status.success(),
        "callable dedup fixture failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let asm = fs::read_to_string(dir.join("main.s")).expect("failed to read callable assembly");
    assert_eq!(asm.matches("_eir_callable_argument_normalizer:\n").count(), 1,
        "unrestricted call sites must share one candidate resolver");
    assert!(asm.contains("_callable_invoker_"), "the shared resolver emits native invokers");
    for name in ["first", "second"] {
        let body = asm.split_once(&format!("@fn name={name} symbol=")).unwrap().1
            .split_once(&format!("@endfn name={name}")).unwrap().0;
        assert_eq!(body.matches("_eir_callable_argument_normalizer").count(), 1,
            "{name}: each call site reuses the module resolver");
        assert!(!asm.contains(&format!("_eir_{name}_callable_invoker")),
            "{name}: candidate invokers must not be attributed to a call site");
    }

    let run = run_binary(&dir.join("main"), &dir);
    assert!(
        run.status.success(),
        "callable dedup fixture failed at runtime: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(String::from_utf8_lossy(&run.stdout), "23");
}

/// Verifies `--emit-ir` prints textual EIR and stops before assembly, object,
/// or binary emission.
#[test]
fn test_cli_emit_ir_prints_eir_only() {
    let dir = make_cli_test_dir("elephc_cli_emit_ir");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function greet(): int {
    return 7;
}
echo greet();
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--emit-ir")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --emit-ir");

    assert!(
        output.status.success(),
        "elephc build --emit-ir failed: stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    assert!(stdout.contains("module target="), "missing module header: {stdout}");
    assert!(stdout.contains("function greet"), "missing lowered function: {stdout}");
    assert!(stdout.contains("const_i64 7"), "missing lowered return literal: {stdout}");
    assert!(stdout.contains("function {main}"), "missing lowered main function: {stdout}");
    assert!(
        !dir.join("main.s").exists(),
        "--emit-ir should not emit assembly files"
    );
    assert!(
        !dir.join("main.o").exists(),
        "--emit-ir should not emit object files"
    );
    assert!(
        !dir.join("main").exists(),
        "--emit-ir should not emit binaries"
    );
}

/// Verifies that passing `--emit-asm` and `--check` together fails with a
/// "mutually exclusive" error message.
#[test]
fn test_cli_rejects_emit_asm_and_check_together() {
    let dir = make_cli_test_dir("elephc_cli_flag_conflict");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1;").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--emit-asm")
        .arg("--check")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with conflicting flags");

    assert!(
        !output.status.success(),
        "expected conflicting flags to fail"
    );
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("mutually exclusive"),
        "expected conflict message, got stderr={}",
        String::from_utf8_lossy(&output.stderr)
    );
}

/// Verifies `--emit-ir` participates in the same exclusive output-mode group
/// as `--emit-asm` and `--check`.
#[test]
fn test_cli_rejects_emit_ir_output_mode_conflicts() {
    let dir = make_cli_test_dir("elephc_cli_emit_ir_flag_conflict");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1;").unwrap();

    for conflicting_flag in ["--emit-asm", "--check"] {
        let output = elephc_cli_command(&dir)
            .arg("--emit-ir")
            .arg(conflicting_flag)
            .arg(&php_path)
            .output()
            .expect("failed to run elephc CLI with conflicting --emit-ir flag");

        assert!(
            !output.status.success(),
            "expected --emit-ir {conflicting_flag} to fail"
        );
        assert!(
            String::from_utf8_lossy(&output.stderr).contains("mutually exclusive"),
            "expected conflict message, got stderr={}",
            String::from_utf8_lossy(&output.stderr)
        );
    }
}

/// Verifies `--check --timings` renders the frontend phase table without
/// reporting code generation, assembly, or linking phases.
#[test]
fn test_cli_timings_reports_check_phases() {
    let dir = make_cli_test_dir("elephc_cli_timings_check");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1;").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--check")
        .arg("--timings")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --timings --check");

    assert!(
        output.status.success(),
        "elephc build --timings --check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("Compiler timings"), "missing timings header: {stderr}");
    assert!(stderr.contains("Tokenizing source"), "missing tokenize timing: {stderr}");
    assert!(stderr.contains("Parsing program"), "missing parse timing: {stderr}");
    assert!(stderr.contains("Checking types"), "missing typecheck timing: {stderr}");
    assert!(stderr.contains("Total"), "missing total timing: {stderr}");
    assert!(
        !stderr.contains("Generating native code"),
        "unexpected codegen timing in --check output: {stderr}"
    );
    assert!(
        !stderr.contains("Assembling object file"),
        "unexpected assemble timing in --check output: {stderr}"
    );
    assert!(
        !stderr.contains("Linking native output"),
        "unexpected link timing in --check output: {stderr}"
    );
}

/// Verifies `--timings` renders the native build phases and total duration
/// when compiling a full binary, and that the binary is emitted.
#[test]
fn test_cli_timings_reports_assemble_and_link() {
    let dir = make_cli_test_dir("elephc_cli_timings_build");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1;").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--timings")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --timings");

    assert!(
        output.status.success(),
        "elephc build --timings failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("Generating native code"),
        "missing codegen timing: {stderr}"
    );
    assert!(
        stderr.contains("Assembling object file"),
        "missing assemble timing: {stderr}"
    );
    assert!(
        stderr.contains("Linking native output"),
        "missing link timing: {stderr}"
    );
    assert!(stderr.contains("Total"), "missing total timing: {stderr}");
    assert!(dir.join("main").exists(), "expected compiled binary to exist");
}

/// Verifies the timing report records `Runtime cache: miss` for the first
/// compile and `Runtime cache: hit` for the second without rebuilding it.
#[test]
fn test_cli_runtime_cache_reuses_runtime_object() {
    let dir = make_cli_test_dir("elephc_cli_runtime_cache");
    let cache_root = dir.join("cache-root");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1;").unwrap();

    let first = Command::new(elephc_cli_bin())
        .arg("build")
        .arg("--timings")
        .arg(&php_path)
        .env("XDG_CACHE_HOME", &cache_root)
        .current_dir(&dir)
        .output()
        .expect("failed to run first elephc CLI compile with runtime cache");
    assert!(
        first.status.success(),
        "first cached compile failed: {}",
        String::from_utf8_lossy(&first.stderr)
    );
    let first_stderr = String::from_utf8_lossy(&first.stderr);
    assert!(
        first_stderr.contains("Notes"),
        "expected timing notes after first compile, got stderr={first_stderr}"
    );
    assert!(
        first_stderr.contains("Runtime cache: miss"),
        "expected first compile to miss runtime cache, got stderr={first_stderr}"
    );

    let cache_dir = cache_root.join("elephc");
    let cached_objects: Vec<_> = fs::read_dir(&cache_dir)
        .expect("expected runtime cache directory to exist")
        .map(|entry| entry.expect("cache entry").path())
        .filter(|path| path.extension().and_then(|ext| ext.to_str()) == Some("o"))
        .collect();
    assert_eq!(
        cached_objects.len(),
        1,
        "expected exactly one cached runtime object, got {:?}",
        cached_objects
    );

    let second = Command::new(elephc_cli_bin())
        .arg("build")
        .arg("--timings")
        .arg(&php_path)
        .env("XDG_CACHE_HOME", &cache_root)
        .current_dir(&dir)
        .output()
        .expect("failed to run second elephc CLI compile with runtime cache");
    assert!(
        second.status.success(),
        "second cached compile failed: {}",
        String::from_utf8_lossy(&second.stderr)
    );
    let second_stderr = String::from_utf8_lossy(&second.stderr);
    assert!(
        second_stderr.contains("Notes"),
        "expected timing notes after second compile, got stderr={second_stderr}"
    );
    assert!(
        second_stderr.contains("Runtime cache: hit"),
        "expected second compile to hit runtime cache, got stderr={second_stderr}"
    );
}

/// Verifies `--source-map` emits a sidecar .map file in the v2 schema:
/// versioned envelope, function ranges (user function + main), labels, and
/// opcode-tagged line mappings.
#[test]
fn test_cli_source_map_writes_sidecar_file() {
    let dir = make_cli_test_dir("elephc_cli_source_map");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function foo(int $x): int {
    return $x + 1;
}
echo foo(1);
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--emit-asm")
        .arg("--source-map")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --source-map");

    assert!(
        output.status.success(),
        "elephc build --source-map failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let map_path = dir.join("main.map");
    assert!(map_path.exists(), "expected source map sidecar to exist");
    let map = fs::read_to_string(&map_path).expect("failed to read source map");
    assert!(
        map.contains("\"format\": \"elephc-source-map\""),
        "missing source map format header: {map}"
    );
    assert!(
        map.contains("\"version\": 2"),
        "missing source map schema version: {map}"
    );
    assert!(
        map.contains("\"asm\":"),
        "expected source map to record the asm path: {map}"
    );
    assert!(
        map.contains("\"name\": \"foo\""),
        "expected a function entry for foo: {map}"
    );
    assert!(
        map.contains("\"name\": \"{main}\""),
        "expected a function entry for main: {map}"
    );
    assert!(
        map.contains("\"php_line\": 3"),
        "expected a mapping for the return on PHP line 3: {map}"
    );
    assert!(
        map.contains("\"op\": \""),
        "expected opcode-tagged mappings: {map}"
    );
    assert!(
        map.contains("\"labels\": ["),
        "expected a labels section: {map}"
    );
    assert!(
        map.contains("\"source_sha256\": \""),
        "expected a source checksum: {map}"
    );
    assert!(
        map.contains("\"synthetic\": true") && map.contains("\"synthetic\": false"),
        "expected both user and synthetic function entries: {map}"
    );
    assert!(
        map.contains("\"block\": \"entry\""),
        "expected an entry-block label annotation: {map}"
    );
    assert!(
        map.contains("\"php_end_col\":"),
        "expected expression end positions in mappings: {map}"
    );
    assert!(
        map.contains("\"lines\": ["),
        "expected the PHP-line inverse index: {map}"
    );
}

/// Verifies `--debug-info` injects DWARF line-table directives into the emitted
/// assembly: one `.file 1` header and a `.loc 1 <line> <col>` per source marker.
#[test]
fn test_cli_debug_info_injects_dwarf_line_directives() {
    let dir = make_cli_test_dir("elephc_cli_debug_info");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
echo 1 + 2;
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--emit-asm")
        .arg("--debug-info")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --debug-info");

    assert!(
        output.status.success(),
        "elephc build --debug-info failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let asm_path = dir.join("main.s");
    let asm = fs::read_to_string(&asm_path).expect("failed to read assembly");
    assert!(
        asm.starts_with(".file 1 \""),
        "expected .file header at top of assembly, got: {}",
        &asm[..asm.len().min(120)]
    );
    assert!(
        asm.contains(".loc 1 2 "),
        "expected a .loc directive for PHP line 2: {asm}"
    );
}

/// Verifies the LINKED binary's debug info resolves through `addr2line`, not just the assembly.
///
/// Follow-up for #943. The two fixtures around this one assert assembler DIRECTIVES — a
/// `.file` header, a `.loc`, an escaped `DW_AT_name`. What they cannot say is whether the
/// assembler and linker turned those into debug info a debugger can actually use: a compile
/// unit whose `DW_TAG_subprogram` anchors carry `DW_AT_low_pc`, and a line program covering
/// those addresses. The author measured that separately; CI did not.
///
/// The probe is `addr2line -f` over the bytes of a known function. The exact prologue length
/// is not part of the contract, so the fixture sweeps the first 256 bytes of `greet` rather
/// than naming one offset, and requires at least one of them to answer both the function name
/// and the PHP file and line it came from.
///
/// Linux only, and skipped when binutils is absent: this is about the ELF toolchain's own
/// consumption of what elephc emitted.
#[cfg(target_os = "linux")]
#[test]
fn test_cli_debug_info_resolves_compile_unit_anchors_with_addr2line() {
    /// Reports whether an external tool cannot be invoked for its version probe.
    fn tool_missing(tool: &str) -> bool {
        std::process::Command::new(tool)
            .arg("--version")
            .output()
            .is_err()
    }
    if tool_missing("addr2line") || tool_missing("nm") {
        eprintln!("skipping: binutils addr2line/nm not available");
        return;
    }

    let dir = make_cli_test_dir("elephc_cli_debug_info_addr2line");
    let php_path = dir.join("main.php");
    fs::write(
        &php_path,
        r#"<?php
function greet(): void {
    echo "hi\n";
}
greet();
"#,
    )
    .unwrap();

    // This probes a standalone subprogram anchor, so retain greet's call boundary even
    // when the optimizer can inline a discarded void call and the linker can remove it.
    let output = elephc_cli_command(&dir)
        .arg("--no-ir-opt")
        .arg("--debug-info")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --debug-info");
    assert!(
        output.status.success(),
        "elephc build --debug-info failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let binary = dir.join("main");

    // The symbol prefix differs by target, so both spellings are accepted.
    let symbols = std::process::Command::new("nm")
        .arg(&binary)
        .output()
        .expect("failed to run nm");
    let listing = String::from_utf8_lossy(&symbols.stdout);
    let greet_address = listing
        .lines()
        .find_map(|line| {
            let mut fields = line.split_whitespace();
            let address = fields.next()?;
            let _kind = fields.next()?;
            let name = fields.next()?;
            (name == "_fn_greet" || name == "fn_greet")
                .then(|| u64::from_str_radix(address, 16).ok())
                .flatten()
        })
        .unwrap_or_else(|| panic!("no greet symbol in the linked binary:\n{listing}"));

    let probes: Vec<String> = (0..64)
        .map(|step| format!("0x{:x}", greet_address + step * 4))
        .collect();
    let resolved = std::process::Command::new("addr2line")
        .arg("-f")
        .arg("-e")
        .arg(&binary)
        .args(&probes)
        .output()
        .expect("failed to run addr2line");
    let answers = String::from_utf8_lossy(&resolved.stdout);

    // `addr2line -f` prints the function name and then the source location, per address.
    let expected_location = format!("{}:3", php_path.display());
    let anchored = answers
        .lines()
        .collect::<Vec<_>>()
        .chunks(2)
        .any(|pair| pair.len() == 2 && pair[0] == "greet" && pair[1] == expected_location);
    assert!(
        anchored,
        "no address inside greet resolved to {expected_location}; addr2line said:\n{answers}"
    );
}

/// Verifies `--debug-info` survives a source path that carries assembler string
/// metacharacters. A `\` used to be spliced into `.file`/`.asciz` unescaped, so
/// the assembler rejected the module outright; combined with `"` it terminated
/// the directive string early and let the rest of the path be assembled as
/// directives. The full compile must now succeed and the program must run.
#[test]
fn test_cli_debug_info_escapes_metacharacters_in_source_path() {
    let dir = make_cli_test_dir("elephc_cli_debug_info_escapes");
    // A backslash alone broke the assembler; `\"` was the directive-injection
    // vector. Both are legal filename bytes on every supported target.
    let php_path = dir.join("bs\\la\"sh.php");
    fs::write(
        &php_path,
        r#"<?php
function greet(): void { echo "escaped\n"; }
greet();
"#,
    )
    .unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--debug-info")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc CLI with --debug-info");

    assert!(
        output.status.success(),
        "elephc build --debug-info failed for a path with `\\` and `\"`: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let asm = fs::read_to_string(dir.join("bs\\la\"sh.s")).expect("failed to read assembly");
    let file_line = asm.lines().next().expect("assembly is empty");
    assert!(
        file_line.contains("bs\\\\la\\\"sh.php\""),
        "source path must be escaped inside the .file string: {file_line}"
    );
    assert!(
        asm.contains(".asciz \"") && asm.contains("bs\\\\la\\\"sh.php\""),
        "source path must be escaped inside the compile-unit DW_AT_name too"
    );
    for line in asm.lines() {
        assert!(
            !line.starts_with(".globl bs") && !line.trim_start().starts_with("sh.php"),
            "path bytes leaked out of their directive: {line}"
        );
    }

    let run = std::process::Command::new(dir.join("bs\\la\"sh"))
        .output()
        .expect("failed to run the compiled binary");
    assert!(run.status.success(), "compiled binary did not run");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "escaped\n");
}

/// Debug builds assemble and run methods and generator bodies with separate exceptional cleanup entries.
#[test]
fn test_cli_debug_info_delimits_method_and_generator_cleanup_sections() {
    let dir = make_cli_test_dir("elephc_debug_cleanup_ranges");
    let php_path = dir.join("main.php");
    fs::write(&php_path, r#"<?php
function debugItems(int $value): Generator { yield $value; }
class DebugCleanupRange {
    public function read(int $value): int { return $value + 1; }
    public function items(int $value): Generator { yield $value + 2; }
}
$object = new DebugCleanupRange();
echo $object->read($argc), ":";
foreach (debugItems($argc) as $value) { echo $value, ":"; }
foreach ($object->items($argc) as $value) { echo $value; }
"#).unwrap();
    let output = elephc_cli_command(&dir).arg("--debug-info").arg(&php_path).output().unwrap();
    assert!(output.status.success(), "debug compilation failed: {}", String::from_utf8_lossy(&output.stderr));
    let run = Command::new(dir.join("main")).output().unwrap();
    assert!(run.status.success(), "debug binary failed: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "2:1:3");
}

/// Opaque eval registers native invokers without moving the enclosing PHP debug range to another section.
#[test]
fn test_cli_debug_info_preserves_sections_around_eval_invokers() {
    let dir = make_cli_test_dir("elephc_debug_eval_invoker_ranges");
    let php_path = dir.join("main.php");
    fs::write(&php_path, r#"<?php
function debugEvalValue(int $value): int { return $value + 1; }
function debugEvalDispatch(string $source): void { eval($source); }
class DebugEvalConsumer {
    public function apply(callable $callback): int { return $callback(4); }
}
$source = 'echo debugEvalValue(2), ":", (new DebugEvalConsumer())->apply("debugEvalValue"); // ' . $argc;
debugEvalDispatch($source);
"#).unwrap();
    let output = elephc_cli_command(&dir).arg("--debug-info").arg(&php_path).output().unwrap();
    assert!(output.status.success(), "debug eval compilation failed: {}", String::from_utf8_lossy(&output.stderr));
    let run = Command::new(dir.join("main")).output().unwrap();
    assert!(run.status.success(), "debug eval binary failed: {}", String::from_utf8_lossy(&run.stderr));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "3:5");
}

/// Lists the symbol names `nm` reports from a linked binary's symbol table.
/// A fully stripped executable yields an empty list: `nm` either prints
/// nothing, reports "no symbols", or exits non-zero depending on the platform,
/// and all three shapes collapse to "no names" here.
fn symbol_table_names(binary: &Path) -> Vec<String> {
    let output = Command::new("nm")
        .arg(binary)
        .output()
        .expect("failed to run nm on the compiled binary");
    if !output.status.success() {
        return Vec::new();
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter(|line| !line.contains("no symbols"))
        .filter_map(|line| line.split_whitespace().last().map(str::to_string))
        .collect()
}

/// Verifies linked executables are stripped of their symbol table by default
/// and that `--keep-symbols` retains it (runtime helper names become visible).
#[test]
fn test_cli_executables_strip_symbols_by_default_and_keep_symbols_retains_them() {
    let dir = make_cli_test_dir("elephc_cli_strip");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php echo 1 + 2;").unwrap();

    let stripped_build = elephc_cli_command(&dir)
        .arg(&php_path)
        .output()
        .expect("failed to run elephc for the default (stripped) build");
    assert!(
        stripped_build.status.success(),
        "default build failed: {}",
        String::from_utf8_lossy(&stripped_build.stderr)
    );
    let stripped_names = symbol_table_names(&dir.join("main"));
    assert!(
        !stripped_names.iter().any(|name| name.contains("__rt_")),
        "default build must not keep runtime helper names in its symbol table: {:?}",
        stripped_names
    );

    let kept_build = elephc_cli_command(&dir)
        .arg("--keep-symbols")
        .arg(&php_path)
        .output()
        .expect("failed to run elephc build --keep-symbols");
    assert!(
        kept_build.status.success(),
        "--keep-symbols build failed: {}",
        String::from_utf8_lossy(&kept_build.stderr)
    );
    let kept_names = symbol_table_names(&dir.join("main"));
    assert!(
        kept_names.iter().any(|name| name.contains("__rt_")),
        "--keep-symbols must retain runtime helper names in the symbol table"
    );
    assert!(
        kept_names.len() > stripped_names.len(),
        "--keep-symbols must keep strictly more symbols ({}) than the stripped default ({})",
        kept_names.len(),
        stripped_names.len()
    );
}

/// Returns the `incl` percentage the exact profile reports for `name`.
///
/// The table prints one row per function as `<name> <bar> incl <n>%  self …`.
/// Parsing the number rather than matching a literal keeps the assertion about
/// the attribution instead of about the formatting.
#[cfg(test)]
fn exact_incl_percent(report: &str, name: &str) -> f64 {
    for line in report.lines() {
        let mut fields = line.split_whitespace();
        if fields.next() != Some(name) {
            continue;
        }
        let Some(index) = line.find("incl") else {
            continue;
        };
        let after = &line[index + 4..];
        let Some(percent) = after.split('%').next() else {
            continue;
        };
        if let Ok(value) = percent.trim().parse::<f64>() {
            return value;
        }
    }
    panic!("the profile has no row for `{name}`:\n{report}");
}

/// A suspended coroutine is not charged for what its consumer does.
///
/// The only test on this branch that runs with the profiler ACTIVE. Every other
/// check of the attribution is either a unit test driving `State` directly — which
/// cannot see the emitted hooks — or the dormant-output test above, which asserts
/// the profiler stays quiet and so is blind to what it says when it speaks.
///
/// `yield` and `Fiber::suspend` switch stacks rather than returning, so the body's
/// frame used to stay open across everything the consumer did next: it became the
/// caller of that work and the owner of its cost. Measured before the fix, a
/// generator body that ran 23 µs reported **99.8%** of the program's inclusive
/// time, and the call graph carried an edge from it to a function the loop called
/// and the generator never did. A delegating generator reported 52.6% for the same
/// reason on the `yield from` half.
///
/// The thresholds are deliberately loose. The gap being asserted is three orders
/// of magnitude — a coroutine that runs microseconds against a consumer that runs
/// milliseconds — so anything under 10% passes and every shape of the defect
/// lands far above it.
///
/// `heavy` runs 24,000,000 rounds per call so its work keeps dominating both the fixed
/// drain and dispatch overhead and a few milliseconds lost inside `{main}`. At 1,200,000
/// rounds it took about 4 ms in total, so 2.9 ms charged to `{main}` on a CI runner left
/// it at 63-66%, failing the >90% control while the coroutines stayed far below 10%.
#[test]
fn test_cli_monitor_does_not_charge_a_coroutine_for_its_consumer() {
    let dir = make_cli_test_dir("elephc_cli_monitor_coroutine");
    fs::write(
        dir.join("coro.php"),
        "<?php\n\
         function heavy(int $rounds): int { $n = 0; for ($i = 0; $i < $rounds; $i++) { $n += $i; } return $n; }\n\
         function inner(): iterable { yield 1; yield 2; }\n\
         function outer(): iterable { yield 0; yield from inner(); }\n\
         function body(): int { Fiber::suspend(1); return 7; }\n\
         function drain(): int {\n\
         $t = 0;\n\
         foreach (outer() as $v) { $t += heavy(24000000); }\n\
         $f = new Fiber('body');\n\
         $f->start();\n\
         $t += heavy(24000000);\n\
         $f->resume(0);\n\
         return $t + $f->getReturn();\n\
         }\n\
         echo drain();\n",
    )
    .expect("failed to write the coroutine fixture");

    let compile = elephc_cli_command(&dir)
        .args(["--with-monitoring", "coro.php"])
        .output()
        .expect("failed to compile the coroutine fixture");
    assert!(
        compile.status.success(),
        "compile failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );

    let watched = elephc_root_command(&dir)
        .args(["monitor", "./coro", "--dot", "coro.dot"])
        .output()
        .expect("failed to run elephc monitor");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&watched.stdout),
        String::from_utf8_lossy(&watched.stderr)
    );

    assert!(
        exact_incl_percent(&report, "heavy") > 90.0,
        "the consumer's own work should dominate:\n{report}"
    );
    for coroutine in ["outer", "inner", "body"] {
        let share = exact_incl_percent(&report, coroutine);
        assert!(
            share < 10.0,
            "`{coroutine}` was charged {share}% of the program while suspended:\n{report}"
        );
    }

    // The edge is the other half: a suspended coroutine that keeps its frame is
    // read as the CALLER of whatever the consumer does next, so the graph gains
    // an edge that does not exist. `drain` is what calls `heavy`.
    let graph = fs::read_to_string(dir.join("coro.dot")).expect("monitor wrote no graph");
    let node_of = |name: &str| -> Option<String> {
        graph.lines().find_map(|line| {
            let (id, rest) = line.trim().split_once(" [label=\"")?;
            rest.starts_with(name).then(|| id.to_string())
        })
    };
    let heavy = node_of("heavy").expect("the graph has no `heavy` node");
    for coroutine in ["outer", "inner", "body"] {
        if let Some(node) = node_of(coroutine) {
            assert!(
                !graph.contains(&format!("{node} -> {heavy}")),
                "the graph says `{coroutine}` calls `heavy`, which it never does:\n{graph}"
            );
        }
    }
}

/// A coroutine resumed with a pending exception gets its frame back before its
/// own handler runs.
///
/// `__rt_fiber_suspend` does not always return to the suspension site. Three
/// paths leave without returning — `Fiber::suspend()` outside a fiber, a live
/// `unserialize()`, and a `Fiber::throw()`/`Generator::throw()` delivered on
/// resume — and all three reach PHP handlers. The second half of the bracket at
/// the suspension site is skipped, so the activation stayed parked while its own
/// `catch` ran.
///
/// The edge is what says it: `body`'s handler calls `heavy`, so `body → heavy`
/// is the true edge. With the activation still parked, `heavy` entered on a
/// stack whose top was the CONSUMER, and the graph read `drive → heavy` — a call
/// `drive` never makes. Asserting an edge that must EXIST, where the sibling
/// test asserts ones that must not.
///
/// The third path is the one real async code hits; the first two are error
/// paths that reach the same helper and are covered by the same hook.
#[test]
fn test_cli_monitor_restores_a_coroutine_resumed_into_a_throw() {
    let dir = make_cli_test_dir("elephc_cli_monitor_fiber_throw");
    fs::write(
        dir.join("ft.php"),
        "<?php\n\
         function heavy(int $rounds): int { $n = 0; for ($i = 0; $i < $rounds; $i++) { $n += $i; } return $n; }\n\
         function body(): int {\n\
         $t = 0;\n\
         try { Fiber::suspend(1); } catch (RuntimeException $e) { $t += heavy(300000); }\n\
         return $t;\n\
         }\n\
         function drive(): int {\n\
         $f = new Fiber('body');\n\
         $f->start();\n\
         $f->throw(new RuntimeException('x'));\n\
         return $f->getReturn();\n\
         }\n\
         echo drive();\n",
    )
    .expect("failed to write the fiber-throw fixture");

    let compile = elephc_cli_command(&dir)
        .args(["--with-monitoring", "ft.php"])
        .output()
        .expect("failed to compile the fiber-throw fixture");
    assert!(
        compile.status.success(),
        "compile failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );

    let watched = elephc_root_command(&dir)
        .args(["monitor", "./ft", "--dot", "ft.dot"])
        .output()
        .expect("failed to run elephc monitor");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&watched.stdout),
        String::from_utf8_lossy(&watched.stderr)
    );
    assert!(
        report.contains("44999850000"),
        "the program's own answer changed, so the hooks are not transparent:\n{report}"
    );

    let graph = fs::read_to_string(dir.join("ft.dot")).expect("monitor wrote no graph");
    let node_of = |name: &str| -> String {
        graph
            .lines()
            .find_map(|line| {
                let (id, rest) = line.trim().split_once(" [label=\"")?;
                rest.starts_with(name).then(|| id.to_string())
            })
            .unwrap_or_else(|| panic!("the graph has no `{name}` node:\n{graph}"))
    };
    let (body, drive, heavy) = (node_of("body"), node_of("drive"), node_of("heavy"));
    assert!(
        graph.contains(&format!("{body} -> {heavy}")),
        "the handler's work was not attributed to the coroutine that ran it:\n{graph}"
    );
    assert!(
        !graph.contains(&format!("{drive} -> {heavy}")),
        "the graph says `drive` calls `heavy`, which only holds while `body` is \
         still parked:\n{graph}"
    );
}

/// `--live` works on every platform, because it asks the target it launched.
///
/// Deliberately NOT gated on macOS, which is the whole point of the test. The
/// live view used to read its own child from the outside, through a tool that
/// ships on macOS alone, and was refused everywhere else — for a program this
/// process had started ITSELF and could simply have asked. It now hands the
/// child a socketpair, exactly as the exact path always has, and the probe
/// answers snapshots on it.
///
/// The fixture runs to a wall-clock DEADLINE rather than an iteration count. A
/// count is a bet on the machine: calibrated here it gave five windows, and on a
/// faster CI runner the program finished inside the second one, so the loop saw
/// the child exit before it could redraw and the test failed for a reason that
/// had nothing to do with what it measures. Six seconds against a one-second
/// window leaves room on any machine, in both directions.
///
/// Three things are asserted, and the third is the one a reader would not think
/// of. Windows advance, so the loop is really looping. A PHP function is named,
/// so the answer carries symbolised frames rather than an empty table anyone
/// could produce. And the program's own output survives while the profiler's
/// does not: asking wakes the EXACT profiler too, which writes its table to
/// stderr at exit, and forwarding that would print a raw dump under the live
/// view as if the program had written it.
#[test]
fn test_cli_monitor_live_needs_no_external_sampler() {
    let dir = make_cli_test_dir("elephc_cli_monitor_live");
    fs::write(
        dir.join("hot.php"),
        "<?php\n\
         function spin(int $rounds): int { $n = 0; for ($i = 0; $i < $rounds; $i++) { $n = ($n + $i) % 1000003; } return $n; }\n\
         function descend(int $depth, int $rounds): int {\n\
         if ($depth <= 0) { return spin($rounds); }\n\
         return descend($depth - 1, $rounds) % 1000003;\n\
         }\n\
         $t = 0;\n\
         $deadline = microtime(true) + 6.0;\n\
         while (microtime(true) < $deadline) { $t = ($t + descend(6, 400000)) % 1000003; }\n\
         echo 'done', $t;\n",
    )
    .expect("failed to write the live fixture");

    let compile = elephc_cli_command(&dir)
        .args(["--with-monitoring", "hot.php"])
        .output()
        .expect("failed to compile the live fixture");
    assert!(
        compile.status.success(),
        "compile failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );

    let watched = elephc_root_command(&dir)
        .args(["monitor", "./hot", "--live", "--duration", "1"])
        .output()
        .expect("failed to run elephc monitor --live");
    let stdout = String::from_utf8_lossy(&watched.stdout).to_string();
    let stderr = String::from_utf8_lossy(&watched.stderr).to_string();
    let report = format!("{stdout}{stderr}");

    assert!(
        report.contains("window 2"),
        "the live loop produced no second window:\n{report}"
    );
    assert!(
        report.contains("descend"),
        "the live table named no PHP function, so the frames were not symbolised:\n{report}"
    );
    assert!(
        report.contains("done"),
        "the program's own output was swallowed:\n{report}"
    );
    for leaked in ["elephc-probe:", "elephc-instr:"] {
        assert!(
            !report.contains(leaked),
            "raw profiler output reached the operator under the live view ({leaked}):\n{report}"
        );
    }
}

/// `--live` on a `.php` SOURCE, which is the way a user actually reaches it.
///
/// The live view asks the program it launched, so the program has to carry the
/// probe — and the live path compiled the source with `--debug-info` instead of
/// `--with-monitoring`, producing a binary with nothing listening. `monitor`
/// then opened a channel, waited out every window for an ACK that could not
/// come, and reported an empty table for a program running perfectly well.
///
/// Nothing caught it because the test above compiles the fixture by hand first
/// and monitors the BINARY. That is a real path, but it is not the one the
/// documentation puts first, and between them they left the common case
/// uncovered. This runs `monitor hot.php --live` and nothing else.
#[test]
fn test_cli_monitor_live_compiles_the_source_with_the_probe() {
    let dir = make_cli_test_dir("elephc_cli_monitor_live_source");
    fs::write(
        dir.join("hot.php"),
        "<?php\n\
         function spin(int $rounds): int { $n = 0; for ($i = 0; $i < $rounds; $i++) { $n = ($n + $i) % 1000003; } return $n; }\n\
         function descend(int $depth, int $rounds): int {\n\
         if ($depth <= 0) { return spin($rounds); }\n\
         return descend($depth - 1, $rounds) % 1000003;\n\
         }\n\
         $t = 0;\n\
         $deadline = microtime(true) + 6.0;\n\
         while (microtime(true) < $deadline) { $t = ($t + descend(6, 400000)) % 1000003; }\n\
         echo 'done', $t;\n",
    )
    .expect("failed to write the live source fixture");

    // No `--with-monitoring` step. That is the point of the test.
    let watched = elephc_root_command(&dir)
        .args(["monitor", "hot.php", "--live", "--duration", "1"])
        .output()
        .expect("failed to run elephc monitor hot.php --live");
    let stdout = String::from_utf8_lossy(&watched.stdout).to_string();
    let stderr = String::from_utf8_lossy(&watched.stderr).to_string();
    let report = format!("{stdout}{stderr}");

    assert!(
        report.contains("descend"),
        "the live table named no PHP function, so the source was compiled without the probe \
         and the child had nothing to answer with:\n{report}"
    );
    assert!(
        !report.contains("did not answer within the window"),
        "the child never answered, which is what a binary compiled without the probe does:\n{report}"
    );
    assert!(
        report.contains("done"),
        "the program's own output was swallowed:\n{report}"
    );
}

/// End-to-end `--with-monitoring`: a binary that carries the tooling is silent
/// until asked, and reports fully when `monitor` asks.
///
/// Both halves matter. The silence is the property that makes the capability
/// safe to ship — a program that starts emitting profiler output on its own
/// stderr would be a surprise its author cannot explain. And the reporting is
/// what the capability is for. Asserting only one of them would let the other
/// break unnoticed.
///
/// macOS-only: the fixture is CPU-bound so SIGPROF samples are guaranteed.
#[cfg(target_os = "macos")]
#[test]
fn test_cli_probe_embeds_in_process_sampler() {
    let dir = make_cli_test_dir("elephc_cli_probe");
    fs::write(
        dir.join("burn.php"),
        "<?php\nfunction burn(int $depth): int { $n = 0; for ($i = 0; $i < 6000000; $i = $i + 1) { $n = ($n + $i) % 1000003; } if ($depth > 0) { $n = ($n + burn($depth - 1)) % 1000003; } return $n; }\necho burn(4);\n",
    )
    .expect("failed to write the probe fixture");

    let compile = elephc_cli_command(&dir)
        .args(["--with-monitoring", "burn.php"])
        .output()
        .expect("failed to run elephc build --with-monitoring");
    assert!(
        compile.status.success(),
        "probe compile failed\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&compile.stdout),
        String::from_utf8_lossy(&compile.stderr)
    );

    // Run on its own: capable, but nobody asked.
    let alone = std::process::Command::new(dir.join("burn"))
        .output()
        .expect("failed to run the monitored binary");
    assert!(alone.status.success(), "monitored binary did not run");
    assert_eq!(String::from_utf8_lossy(&alone.stdout), "855");
    let quiet = String::from_utf8_lossy(&alone.stderr);
    assert!(
        !quiet.contains("elephc-probe") && !quiet.contains("elephc-instr"),
        "a binary nobody asked must not announce a profiler: {quiet}"
    );

    // Run through `monitor`, which asks over the control channel.
    let watched = elephc_root_command(&dir)
        .args(["monitor", "./burn"])
        .output()
        .expect("failed to run elephc monitor");
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&watched.stdout),
        String::from_utf8_lossy(&watched.stderr)
    );
    assert!(
        report.contains("burn"),
        "the profile should name the PHP function, symbolized from the embedded table: {report}"
    );
}


/// Verifies a bridge-archive override that points somewhere without the archive is reported as
/// an override, through the real `archive_path` routing rather than the validator alone.
///
/// `ELEPHC_<NAME>_LIB_DIR` REPLACES the search instead of joining it: resolution returns on a
/// non-empty override before a single fallback is read. The failure used to render the generic
/// message anyway, which listed four directories it had not consulted and then recommended
/// keeping the archives next to the elephc binary — a location this run will not look at while
/// the variable stays set, so someone who has already done that follows the advice and stays
/// broken (issue #517).
///
/// This goes through the CLI on purpose. A unit test that calls the validator directly would
/// still pass if `archive_path` went back to the generic error, because the routing is the part
/// that decides which message a user sees. The override reaches the compiler as a CHILD process
/// environment variable, so it cannot race other tests in the same process.
#[test]
fn test_cli_bridge_override_miss_reports_the_override_not_the_fallbacks() {
    let dir = make_cli_test_dir("elephc_cli_bridge_override");
    let empty = dir.join("no-archives-here");
    fs::create_dir_all(&empty).expect("create the empty override directory");
    fs::write(dir.join("main.php"), "<?php\necho \"hi\\n\";\n")
        .expect("write the web fixture");

    let output = elephc_cli_command(&dir)
        .env("ELEPHC_WEB_LIB_DIR", &empty)
        .args(["-q", "--web", "main.php"])
        .output()
        .expect("failed to run elephc build --web");

    assert!(
        !output.status.success(),
        "an override without the archive must fail the link"
    );
    let report = format!(
        "{}{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    let override_dir = empty.display().to_string();

    assert!(
        report.contains("needs: libelephc_web.a"),
        "the message must name the archive:\n{report}"
    );
    assert!(
        report.contains(&override_dir),
        "the message must name the directory it actually read:\n{report}"
    );
    assert!(
        report.contains("takes priority over every other location"),
        "the message must say the override is what stopped the search:\n{report}"
    );
    assert!(
        report.contains("unset ELEPHC_WEB_LIB_DIR"),
        "the message must offer unsetting the override as a way out:\n{report}"
    );
    assert!(
        !report.contains("keep the bridge archives next to the elephc binary"),
        "advice the override would ignore must not be offered:\n{report}"
    );
    assert!(
        !report.contains("target/debug"),
        "a fallback that was never consulted must not be reported as searched:\n{report}"
    );

    // The same build links once the override is gone, which is what makes that last sentence
    // actionable rather than decorative.
    let recovered = elephc_cli_command(&dir)
        .args(["-q", "--web", "main.php"])
        .output()
        .expect("failed to re-run elephc build --web");
    assert!(
        recovered.status.success(),
        "the same build must succeed without the override:\nstdout: {}\nstderr: {}",
        String::from_utf8_lossy(&recovered.stdout),
        String::from_utf8_lossy(&recovered.stderr)
    );
}

/// A line past column 65,535 in an INCLUDED file compiles, and `--source-map` gives its tokens the
/// same exact positions as the same line in the root file.
///
/// The included file's end columns are packed into 16 bits: past that the compile aborted
/// ("included-source column exceeds packed span range", #1292), and a saturated end made every
/// token starting past column 65535 lose its end in the map (`php_end_col: null`, #1306).
#[test]
fn test_cli_source_map_keeps_long_included_line_ends() {
    // `strlen($x)` sits after column 70,000 on line 2.
    let body = format!("<?php\n$x = '{}'; echo strlen($x), \"\\n\";\n", "a".repeat(70_000));
    let map_of = |label: &str, files: &[(&str, &str)]| -> Vec<serde_json::Value> {
        let dir = make_cli_test_dir(label);
        for (name, source) in files {
            fs::write(dir.join(name), source).unwrap();
        }
        let output = elephc_cli_command(&dir)
            .arg("--emit-asm")
            .arg("--source-map")
            .arg(dir.join("main.php"))
            .output()
            .expect("failed to run elephc CLI with --source-map");
        assert!(
            output.status.success(),
            "{label}: elephc build --source-map failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let raw = fs::read_to_string(dir.join("main.map")).expect("failed to read source map");
        let doc: serde_json::Value = serde_json::from_str(&raw).expect("valid JSON");
        let mut wide: Vec<serde_json::Value> = Vec::new();
        let mut collect = |value: &serde_json::Value| {
            if value.get("php_line").and_then(|v| v.as_u64()) == Some(2)
                && value.get("php_col").and_then(|v| v.as_u64()).is_some_and(|col| col > 65_535)
            {
                let mut entry = value.clone();
                if let Some(object) = entry.as_object_mut() {
                    object.remove("asm_line");
                }
                wide.push(entry);
            }
        };
        /// Visits `value`, then every array item and object field nested inside it, depth first.
        fn walk(value: &serde_json::Value, visit: &mut dyn FnMut(&serde_json::Value)) {
            visit(value);
            match value {
                serde_json::Value::Array(items) => items.iter().for_each(|item| walk(item, visit)),
                serde_json::Value::Object(fields) => fields.values().for_each(|item| walk(item, visit)),
                _ => {}
            }
        }
        walk(&doc, &mut collect);
        wide
    };

    let included = map_of(
        "elephc_cli_source_map_long_include",
        &[("long.php", body.as_str()), ("main.php", "<?php\ninclude __DIR__ . '/long.php';\n")],
    );
    let root = map_of("elephc_cli_source_map_long_root", &[("main.php", body.as_str())]);

    assert!(!root.is_empty(), "the root map has no entry past column 65,535");
    // `strlen($x)` starts at column 70,015: with a saturated end it mapped as a point span.
    // (The `"\n"` literal maps as a point span in BOTH files, so it is not the oracle.)
    let strlen = included
        .iter()
        .find(|entry| entry["op"] == "str_len")
        .unwrap_or_else(|| panic!("no str_len entry past column 65,535: {included:#?}"));
    assert_eq!(strlen["php_col"], 70_015);
    assert_eq!(strlen["php_end_col"], 70_025, "the included strlen() lost its end: {strlen}");
    assert_eq!(included, root, "the included line maps differently from the same root line");
}

/// `monitor <script> --apm` records every run of a script as one transaction,
/// named by its console command, keeps them in the store, counts a failed run
/// as an error, and hands the script's own exit code back — the property a
/// cron line wrapped in `elephc monitor` depends on.
#[test]
fn test_cli_monitor_apm_records_script_runs() {
    let dir = make_cli_test_dir("elephc_cli_monitor_apm_runs");
    fs::write(
        dir.join("console.php"),
        "<?php\n$command = $argv[1] ?? 'list';\nif ($command === 'app:broken') { exit(3); }\necho \"ran $command\\n\";\n",
    )
    .expect("failed to write the console fixture");
    let compile = elephc_cli_command(&dir)
        .args(["--with-monitoring", "console.php"])
        .output()
        .expect("failed to compile the console fixture");
    assert!(compile.status.success(), "{}", String::from_utf8_lossy(&compile.stderr));
    let store = dir.join("apm-store");
    let run = |args: &[&str]| {
        let output = elephc_root_command(&dir)
            .args(["monitor", "./console", "--apm", "--store"])
            .arg(&store)
            .arg("--")
            .args(args)
            .output()
            .expect("failed to run elephc monitor --apm");
        let stdout = String::from_utf8_lossy(&output.stdout).to_string();
        (output.status.code(), stdout)
    };

    // A data argument after the command does not split the transaction.
    let (code, first) = run(&["app:import", "rows-17.csv"]);
    assert_eq!(code, Some(0), "{first}");
    assert!(first.contains("ran app:import"), "the script's output was lost: {first}");
    assert!(first.contains("this run:") && first.contains("exit 0"), "{first}");
    assert!(first.contains("CLI console app:import — 1 run"), "{first}");
    let (_, second) = run(&["app:import", "rows-18.csv"]);
    assert!(second.contains("CLI console app:import — 2 runs"), "{second}");

    let (code, failed) = run(&["app:broken"]);
    assert_eq!(code, Some(3), "monitor --apm must hand back the script's exit code: {failed}");
    assert!(failed.contains("exit 3"), "{failed}");
    assert!(failed.contains("CLI console app:broken — 1 run"), "{failed}");
    assert!(failed.contains("100.0%"), "a failed run is counted as failed: {failed}");

    // A budget that fails too does not hide the script's own failure; for a
    // script that succeeded, the failed budget is the code (review).
    let budget = |args: &[&str]| {
        elephc_root_command(&dir)
            .args(["monitor", "./console", "--apm", "--assert", "calls:main<=0", "--"])
            .args(args)
            .output()
            .expect("failed to run elephc monitor --apm --assert")
            .status
            .code()
    };
    assert_eq!(budget(&["app:broken"]), Some(3), "the script's failure wins over the budget's");
    assert_eq!(budget(&["app:import"]), Some(2), "a script that succeeded reports the failed budget");

    // One line per run, across however many day files the runs straddled
    // (a run at 23:59:59 UTC and the next at 00:00:01 land in two).
    let day_files = |prefix: &str| -> usize {
        fs::read_dir(&store)
            .expect("the store exists")
            .flatten()
            .filter(|entry| {
                let name = entry.file_name().to_string_lossy().to_string();
                name.starts_with(prefix) && !name.starts_with("apm-captures-") && name.ends_with(".jsonl")
            })
            .map(|entry| fs::read_to_string(entry.path()).expect("a day file is readable").lines().count())
            .sum()
    };
    assert_eq!(day_files("apm-"), 3, "one stored window per run");
    // Each run's exact profile is kept beside it, dated, for the page to find by period.
    let captures: usize = fs::read_dir(&store)
        .expect("the store exists")
        .flatten()
        .filter(|entry| entry.file_name().to_string_lossy().starts_with("apm-captures-"))
        .map(|entry| fs::read_to_string(entry.path().join("index.jsonl")).unwrap_or_default().lines().count())
        .sum();
    assert_eq!(captures, 3, "one stored profile per run");
    // A wrapped cron run leaves nothing next to the script: the Speedscope
    // export is written only when --out asks for it (review).
    assert!(
        !dir.join("console.speedscope.json").exists(),
        "--apm wrote a profile nobody asked for, whose failure would have replaced the exit code"
    );
}

/// A monitored build publishes the profiler's capture functions to the probe
/// before `elephc_probe_init` starts the endpoint's thread: an `--exact` ask
/// answered in between read an empty slot and was told the binary carries no
/// profiler (review).
#[test]
fn test_cli_capture_slots_are_published_before_the_probe_starts() {
    let dir = make_cli_test_dir("elephc_cli_capture_slots_order");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php\necho 1;\n").unwrap();
    let output = elephc_cli_command(&dir)
        .args(["--with-monitoring", "--target", "linux-x86_64", "--emit-asm"])
        .arg(&php_path)
        .output()
        .expect("failed to emit x86_64 assembly");
    assert!(output.status.success(), "--emit-asm failed: {}", String::from_utf8_lossy(&output.stderr));
    let asm = fs::read_to_string(dir.join("main.s")).expect("expected target assembly output");
    let lines: Vec<&str> = asm.lines().map(str::trim).collect();
    let init = lines
        .iter()
        .position(|line| line.starts_with("call elephc_probe_init"))
        .expect("a monitored build starts the probe");
    let slots: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, line)| line.contains("elephc_probe_instr_capture"))
        .map(|(index, _)| index)
        .collect();
    assert_eq!(slots.len(), 4, "the four capture slots are stored:\n{asm}");
    assert!(slots.iter().all(|slot| *slot < init), "every slot is stored before the probe starts");
}
/// iOS is a supported compile target but the FFI bridge's dynamic loader is not part of the
/// iOS artifact set: the compiler must fail with an explicit diagnostic instead of an
/// unresolved `elephc_ffi_*` symbol at link time.
#[test]
fn test_cli_rejects_ffi_on_ios_targets() {
    let dir = make_cli_test_dir("elephc_cli_ffi_ios");
    let php_path = dir.join("main.php");
    fs::write(&php_path, "<?php $ffi = FFI::new(\"int\");").unwrap();

    let output = elephc_cli_command(&dir)
        .arg("--target")
        .arg("ios-arm64")
        .arg("--emit")
        .arg("staticlib")
        .arg(&php_path)
        .output()
        .expect("failed to run the iOS FFI CLI probe");

    assert!(!output.status.success(), "iOS FFI must be rejected");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("PHP FFI is not supported on iOS targets"),
        "missing the iOS FFI diagnostic: {stderr}"
    );
}

/// Declaration-only method probes keep their shell for existence checks without lowering the
/// never-called body, so an otherwise valid program scans and builds successfully.
#[test]
fn test_cli_scan_declaration_only_probe_method_body_is_not_lowered() {
    let dir = make_cli_test_dir("elephc_cli_scan_probe_body_build");
    fs::write(
        dir.join("main.php"),
        "<?php\nclass Holder { public array $items = [1]; }\nfunction source(Holder $h): array { return $h->items; }\nclass Probe {\n    public function hidden(): void {\n        $h = new Holder();\n        $x = &source($h);\n        echo count($x);\n    }\n}\necho method_exists('Probe', 'hidden') ? 'y' : 'n';\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to scan probe fixture");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("\nblockers \u{00b7}"), "{stdout}");

    let built = elephc_root_command(&dir)
        .args(["build", "main.php"])
        .output()
        .expect("failed to build probe fixture");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let run = std::process::Command::new(dir.join("main"))
        .output()
        .expect("failed to run probe binary");
    assert_eq!(String::from_utf8_lossy(&run.stdout), "y");
    let _ = fs::remove_dir_all(&dir);
}

/// Existence-probe targets and unrelated same-named methods stay structural; dynamic probes
/// and literal `is_callable` never turn bodies into executable stubs.
#[test]
fn test_cli_scan_probe_targets_and_method_collisions_stay_inert() {
    let dir = make_cli_test_dir("elephc_cli_scan_probe_targets_inert");
    let cases = [
        "<?php\nclass Helper { public function __construct() { $i = new Imagick(); $i->distortImage(0, [], false); } }\nclass Probe { public $x = new Helper(); }\necho method_exists('Probe', 'anything') ? 'y' : 'n';\n",
        "<?php\nclass Probe {\n    public function collide(): void { $i = new Imagick(); $i->distortImage(0, [], false); }\n    public function target(): void {}\n}\nclass Live { public function collide(): void {} }\n$l = new Live(); $l->collide();\necho method_exists('Probe', 'target') ? 'y' : 'n';\n",
        "<?php\nfunction dead(): void { $i = new Imagick(); $i->distortImage(0, [], false); }\n$name = $argc > 1 ? 'dead' : 'other';\necho function_exists($name) ? 'y' : 'n';\n",
        "<?php\nclass Probe { public function hidden(): void { $i = new Imagick(); $i->distortImage(0, [], false); } }\n$m = $argc > 1 ? 'hidden' : 'missing';\necho method_exists('Probe', $m) ? 'y' : 'n';\n",
        "<?php\nfunction probe_me(): void { $i = new Imagick(); $i->distortImage(0, [], false); }\necho is_callable('probe_me') ? 'y' : 'n';\n",
    ];
    for (index, source) in cases.iter().enumerate() {
        fs::write(dir.join("main.php"), source).unwrap();
        let scanned = elephc_root_command(&dir)
            .args(["scan", "--fail-on=stub", "main.php"])
            .output()
            .expect("failed to scan probe case");
        assert!(
            scanned.status.success(),
            "probe case {index} must not report a stub:\n{}\n{}",
            String::from_utf8_lossy(&scanned.stdout),
            String::from_utf8_lossy(&scanned.stderr)
        );
        let stdout = String::from_utf8_lossy(&scanned.stdout);
        assert!(!stdout.contains("Imagick::distortImage"), "case {index}: {stdout}");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Literal `is_callable` probing an mbstring regex builtin must not add Oniguruma at a
/// checker-error terminal.
#[test]
fn test_cli_scan_is_callable_probe_excluded_from_failure_terminal_packages() {
    let dir = make_cli_test_dir("elephc_cli_scan_probe_packages");
    fs::write(
        dir.join("main.php"),
        "<?php\nis_callable('mb_ereg');\nfunction bad(): int { return 'x'; }\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to scan probe package case");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("oniguruma"), "probe must not demand oniguruma: {stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// `mb_ereg` reports Oniguruma with its source call site on success and failure terminals.
#[test]
fn test_cli_scan_mb_ereg_has_source_site() {
    let dir = make_cli_test_dir("elephc_cli_scan_mb_ereg_site");
    fs::write(dir.join("main.php"), "<?php\nmb_ereg('a', 'b');\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to scan mb_ereg fixture");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("main.php:2:"), "{stdout}");
    assert!(stdout.contains("oniguruma"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// A withheld file's later missing include, class_alias or duplicate import cannot abort
/// the whole scan.
#[test]
fn test_cli_scan_withheld_files_do_not_abort_on_later_load_errors() {
    // Case 1: a later missing include inside an already-withheld file.
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_missing_include");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(dir.join("main.php"), "<?php\nrequire 'lib/a.php';\necho 1;\n").unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\nrequire __DIR__ . '/missing.php';\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken( {\n").unwrap();
    let scanned = elephc_root_command(&dir).args(["scan", "main.php"]).output().unwrap();
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("unscannable"), "{stdout}");
    assert!(stdout.contains("withheld"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);

    // Case 2: unsupported class_alias with autoload=false in the withheld file.
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_alias");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(dir.join("main.php"), "<?php\nrequire 'lib/a.php';\necho 1;\n").unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\nclass_alias('Foo', 'Bar', false);\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken( {\n").unwrap();
    let scanned = elephc_root_command(&dir).args(["scan", "main.php"]).output().unwrap();
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("unscannable"), "{stdout}");
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(!stderr.contains("does not support autoload=false"), "{stderr}");
    let _ = fs::remove_dir_all(&dir);

    // Case 3: duplicate import aliases inside a withheld file.
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_duplicate_use");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(dir.join("main.php"), "<?php\nrequire 'lib/a.php';\necho 1;\n").unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\nuse A\\B as X;\nuse C\\D as X;\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken( {\n").unwrap();
    let scanned = elephc_root_command(&dir).args(["scan", "main.php"]).output().unwrap();
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("unscannable"), "{stdout}");
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(!stderr.contains("Duplicate import alias"), "{stderr}");
    let _ = fs::remove_dir_all(&dir);

    // Case 4: a dynamic include after a broken include inside a withheld chain is dead.
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_dynamic_include");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(dir.join("main.php"), "<?php\nrequire 'lib/a.php';\necho 1;\n").unwrap();
    fs::write(
        dir.join("lib/a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\nrequire $argv[1];\n",
    )
    .unwrap();
    fs::write(dir.join("lib/bad.php"), "<?php function broken( {\n").unwrap();
    let scanned = elephc_root_command(&dir).args(["scan", "main.php"]).output().unwrap();
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("unscannable"), "{stdout}");
    let stderr = String::from_utf8_lossy(&scanned.stderr);
    assert!(!stderr.contains("Runtime-dynamic include"), "{stderr}");
    let _ = fs::remove_dir_all(&dir);
}

/// Checker-error package merging retains uncovered packages when a forced row shares another.
#[test]
fn test_cli_scan_checker_error_merges_forced_and_resolved_packages() {
    let dir = make_cli_test_dir("elephc_cli_scan_checker_merge_packages");
    fs::write(dir.join("main.php"), "<?php\nfinfo_open();\nmissing_function();\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--with-regex", "main.php"])
        .output()
        .expect("failed to scan checker merge fixture");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("libmagic"), "uncovered package must survive: {stdout}");
    assert!(stdout.contains("pcre2"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// Autoloaded bridge-only packages appear on both terminals labeled as autoload provenance.
#[test]
fn test_cli_scan_autoload_bridge_packages_keep_provenance_on_both_terminals() {
    let dir = make_cli_test_dir("elephc_cli_scan_autoload_bridge");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"vendor.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor.php"),
        "<?php\n$data = 'x';\nopenssl_encrypt($data, 'aes-128-cbc', str_repeat('k', 16));\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to scan autoload vendor fixture");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("openssl-crypto"), "vendor bridge package missing: {stdout}");
    assert!(stdout.contains("package[autoload]"), "vendor package must be labeled autoload: {stdout}");

    fs::write(dir.join("main.php"), "<?php\nmissing_function();\n").unwrap();
    let failed = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to scan autoload vendor failure fixture");
    assert_eq!(failed.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&failed.stdout);
    assert!(stdout.contains("openssl-crypto"), "checker error misses vendor bridge: {stdout}");
    assert!(stdout.contains("autoload"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// A declared package is filtered even when only composer-autoloaded vendor code demands it,
/// leaving the stale-lock remediation without a duplicate `package[autoload]` row.
#[test]
fn test_cli_scan_filters_declared_vendor_package_rows() {
    let dir = make_cli_test_dir("elephc_cli_scan_declared_vendor_package");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"vendor.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("vendor.php"),
        "<?php\n$data = 'x';\nopenssl_encrypt($data, 'aes-128-cbc', str_repeat('k', 16));\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    fs::write(
        dir.join("elephc.toml"),
        "[native]\nschema = 1\n[native.dependencies]\nopenssl-crypto = \"3.6.4\"\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to scan declared vendor package fixture");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("native lock is stale"),
        "declared package must report the stale lock: {stdout}"
    );
    assert!(
        stdout.contains("elephc native install"),
        "stale-lock remediation must name install: {stdout}"
    );
    assert!(
        !stdout.contains("package[autoload]"),
        "vendor row must be filtered by the declared package: {stdout}"
    );
    assert!(
        !stdout.contains("openssl_encrypt requires"),
        "vendor use must not be repeated as an undeclared package: {stdout}"
    );

    let _ = fs::remove_dir_all(&dir);
}

/// Malformed project manifests do not preempt a scan that needs no native package, and are
/// reported only when a package is required.
#[test]
fn test_cli_scan_defers_manifest_errors_until_a_package_is_needed() {
    let dir = make_cli_test_dir("elephc_cli_scan_manifest_defer");
    fs::write(dir.join("elephc.toml"), "[native\nschema = 1\n").unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let clean = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to scan clean manifest fixture");
    assert!(clean.status.success(), "{}", String::from_utf8_lossy(&clean.stderr));
    let stderr = String::from_utf8_lossy(&clean.stderr);
    assert!(!stderr.contains("error:"), "{stderr}");

    fs::write(dir.join("main.php"), "<?php\n$ch = curl_init('https://example.com');\n").unwrap();
    let needed = elephc_root_command(&dir)
        .args(["scan", "--fail-on=advisory", "main.php"])
        .output()
        .expect("failed to scan package manifest fixture");
    assert_eq!(needed.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&needed.stdout);
    assert!(stdout.contains("native manifest"), "manifest error must become a package finding: {stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// Dash-prefixed report paths behave identically in split and `=` forms.
#[test]
fn test_cli_scan_dash_prefixed_report_paths_agree() {
    let dir = make_cli_test_dir("elephc_cli_scan_dash_paths");
    fs::write(dir.join("app.php"), "<?php\necho 1;\n").unwrap();
    for args in [
        vec!["scan", "--json", "-report.json", "app.php"],
        vec!["scan", "--json=-report2.json", "app.php"],
        vec!["scan", "--html", "-page.html", "app.php"],
        vec!["scan", "--html=-page2.html", "app.php"],
    ] {
        let output = elephc_root_command(&dir).args(&args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }
    for name in ["-report.json", "-report2.json", "-page.html", "-page2.html"] {
        assert!(dir.join(name).exists(), "{name} must be written");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// `--ascii` leaves no non-ASCII decoration in the HTML template.
#[test]
fn test_cli_scan_ascii_html_template() {
    let dir = make_cli_test_dir("elephc_cli_scan_ascii_html");
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--ascii", "--html", "report.html", "main.php"])
        .output()
        .expect("failed to scan ascii html fixture");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let page = fs::read(dir.join("report.html")).unwrap();
    assert!(
        page.iter().all(|byte| byte.is_ascii()),
        "ASCII HTML must contain no non-ASCII shell decoration"
    );
    let _ = fs::remove_dir_all(&dir);
}

/// A normal build of a self-include via `require_once __FILE__` still runs.
#[test]
fn test_self_include_once_builds_and_runs() {
    let out = compile_and_run_files(
        &[("main.php", "<?php\nrequire_once __FILE__;\necho \"ok\";\n")],
        "main.php",
    );
    assert_eq!(out, "ok");
}

/// Declaration-only probes and structural introspection keep dependencies and property
/// initializers out of the build while still emitting required class shells.
#[test]
fn test_cli_scan_declaration_only_probes_stay_link_inert() {
    let root = make_cli_test_dir("elephc_cli_scan_declaration_only_inert");
    let cases = [
        (
            "function_probe",
            "<?php\nfunction dead_probe_target(): void { finfo_open(); }\necho function_exists('dead_probe_target') ? 'yes' : 'no';\n",
            "yes",
        ),
        (
            "class_probe",
            "<?php\nclass Probe { public function __call(string $name, array $args): mixed { return curl_version(); } }\necho class_exists('Probe') ? \"y\\n\" : \"n\\n\";\n",
            "y\n",
        ),
        (
            "class_methods",
            "<?php\nclass Holder { public array $items = [1]; }\nfunction source(Holder $h): array { return $h->items; }\nclass Unrelated { public function hidden(): void { $h = new Holder(); $x = &source($h); echo count($x); } }\nclass Probe {}\n$u = new Unrelated();\nprint_r(get_class_methods('Probe'));\n",
            "Array\n(\n)\n",
        ),
        (
            "property_initializer",
            "<?php\nclass Helper { public function __construct() {} }\nclass Probe { public $x = new Helper(); }\necho method_exists('Probe', 'anything') ? \"y\\n\" : \"n\\n\";\n",
            "n\n",
        ),
        (
            "dead_callable",
            "<?php\nfunction dead() { array_map('gmp_abs', [1]); }\necho \"ok\\n\";\n",
            "ok\n",
        ),
    ];
    for (name, source, expected) in cases {
        let dir = root.join(name);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("main.php"), source).unwrap();
        let scanned = elephc_root_command(&dir)
            .args(["scan", "--fail-on=stub", "main.php"])
            .output()
            .expect("scan declaration-only case");
        assert!(
            scanned.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&scanned.stdout)
        );
        let stdout = String::from_utf8_lossy(&scanned.stdout);
        assert!(!stdout.contains("stub["), "{name}: {stdout}");
        assert!(!stdout.contains("package["), "{name}: {stdout}");
        let built = elephc_root_command(&dir)
            .args(["build", "main.php"])
            .output()
            .expect("build declaration-only case");
        assert!(
            built.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let run = std::process::Command::new(dir.join("main")).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), expected, "{name}");
    }
    let _ = fs::remove_dir_all(&root);
}

/// Named class-existence and SPL autoload arguments drive autoload exactly like positional ones.
#[test]
fn test_cli_scan_autoload_named_arguments_trigger_same_lookup() {
    let dir = make_cli_test_dir("elephc_cli_scan_autoload_named");
    fs::create_dir_all(dir.join("src")).unwrap();
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"psr-4\":{\"App\\\\\":\"src/\"}}}\n",
    )
    .unwrap();
    fs::write(dir.join("src/Foo.php"), "<?php namespace App; class Foo {}\n").unwrap();
    fs::write(dir.join("src/IFoo.php"), "<?php namespace App; interface IFoo {}\n").unwrap();
    fs::write(dir.join("src/TFoo.php"), "<?php namespace App; trait TFoo {}\n").unwrap();
    fs::write(dir.join("src/EFoo.php"), "<?php namespace App; enum EFoo { case A; }\n").unwrap();
    let cases = [
        ("positional", "<?php\necho class_exists('App\\\\Foo') ? 'yes' : 'no';\n", "yes"),
        ("named", "<?php\necho class_exists(class: 'App\\\\Foo') ? 'yes' : 'no';\n", "yes"),
        (
            "named_both",
            "<?php\necho class_exists(autoload: true, class: 'App\\\\Foo') ? 'yes' : 'no';\n",
            "yes",
        ),
        (
            "interface_named",
            "<?php\necho interface_exists(interface: 'App\\\\IFoo') ? 'yes' : 'no';\n",
            "yes",
        ),
        (
            "trait_named",
            "<?php\necho trait_exists(trait: 'App\\\\TFoo') ? 'yes' : 'no';\n",
            "yes",
        ),
        (
            "enum_named",
            "<?php\necho enum_exists(enum: 'App\\\\EFoo') ? 'yes' : 'no';\n",
            "yes",
        ),
        (
            "spl_named",
            "<?php\nspl_autoload_call(class: 'App\\\\Foo'); echo class_exists('App\\\\Foo', false) ? 'yes' : 'no';\n",
            "yes",
        ),
    ];
    for (name, source, expected) in cases {
        fs::write(dir.join(format!("{name}.php")), source).unwrap();
        let built = elephc_root_command(&dir)
            .args(["build", &format!("{name}.php")])
            .output()
            .expect("build autoload named-argument case");
        assert!(
            built.status.success(),
            "{name}: {}",
            String::from_utf8_lossy(&built.stderr)
        );
        let run = std::process::Command::new(dir.join(name)).output().unwrap();
        assert_eq!(String::from_utf8_lossy(&run.stdout), expected, "{name}");
    }
    let _ = fs::remove_dir_all(&dir);
}

/// Curl prelude warnings stay hidden, `--null-repr` is repeated, option-like report paths
/// are rejected, and checker-error terminals keep extern/intl package requirements.
#[test]
fn test_cli_scan_terminal_options_and_package_provenance() {
    let root = make_cli_test_dir("elephc_cli_scan_terminal_options");
    let dir = root.join("curl");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("main.php"), "<?php\n$ch = curl_init('https://x');\n").unwrap();
    let curl = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("scan curl prelude");
    assert!(curl.status.success());
    let stderr = String::from_utf8_lossy(&curl.stderr);
    assert!(!stderr.contains("Unused variable"), "{stderr}");
    assert!(!stderr.contains("pushedId"), "{stderr}");

    let dir = root.join("options");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("app.php"), "<?php\necho 1;\n").unwrap();
    let json = dir.join("report.json");
    let html = dir.join("report.html");
    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "--null-repr",
            "sentinel",
            "--json",
            "report.json",
            "--html",
            "report.html",
            "app.php",
        ])
        .output()
        .expect("scan null-repr options");
    assert!(scanned.status.success());
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("--null-repr sentinel"), "{stdout}");
    let report = fs::read_to_string(&json).unwrap();
    assert!(report.contains("--null-repr sentinel"), "{report}");
    let page = fs::read_to_string(&html).unwrap();
    assert!(page.contains("--null-repr sentinel"), "{page}");
    for args in [
        vec!["scan", "--json", "-l", "app.php"],
        vec!["scan", "--json", "-D", "app.php"],
        vec!["scan", "--json", "--report.json", "app.php"],
        vec!["scan", "--json=--report.json", "app.php"],
        vec!["scan", "--json=-V", "app.php"],
        vec!["scan", "--html=-V", "app.php"],
    ] {
        let output = elephc_root_command(&dir).args(&args).output().unwrap();
        assert!(!output.status.success(), "{args:?} must be rejected");
    }
    let version = elephc_root_command(&dir)
        .args(["scan", "--json", "-V", "app.php"])
        .output()
        .expect("scan -V global version");
    assert!(version.status.success(), "{}", String::from_utf8_lossy(&version.stderr));
    assert!(!dir.join("-l").exists());
    assert!(!dir.join("-D").exists());
    assert!(!dir.join("-V").exists());

    let dir = root.join("extern");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("fail.php"),
        "<?php\nextern \"elephc_curl\" { function elephc_curl_live_handles(): int; }\necho elephc_curl_live_handles();\nmissing_function();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "fail.php"])
        .output()
        .expect("scan extern checker error");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("package[") && stdout.contains("curl"), "{stdout}");

    let dir = root.join("intl");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("fail.php"),
        "<?php\n$f = new NumberFormatter('en_US', NumberFormatter::DECIMAL);\nmissing_function();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "fail.php"])
        .output()
        .expect("scan intl checker error");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("package[") && stdout.contains("icu"), "{stdout}");
    let _ = fs::remove_dir_all(&root);
}

/// Emitted interface-required methods attribute package needs to the method call site.
#[test]
fn test_cli_scan_interface_emission_attributes_package_site() {
    let dir = make_cli_test_dir("elephc_cli_scan_interface_site");
    fs::write(
        dir.join("main.php"),
        "<?php\ninterface Runner { public function run(): void; }\nclass Foo implements Runner { public function run(): void { $f = finfo_open(); } }\n$foo = new Foo();\necho \"ok\\n\";\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("scan interface emission");
    assert!(scanned.status.success());
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("main.php:3:"), "package row must carry the method call site: {stdout}");
    assert!(stdout.contains("libmagic") && stdout.contains("pcre2"), "{stdout}");
    let _ = fs::remove_dir_all(&dir);
}

/// Autoload probe suppression keeps held-chain ancestors out of discovery: a helper that
/// includes an already-held broken file and code hoisted under it stay withheld.
#[test]
fn test_cli_scan_autoload_probe_keeps_held_chain_ancestors_out() {
    let root = make_cli_test_dir("elephc_cli_scan_probe_held_chain");
    let dir = root.join("ancestor");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"helper.php\"]}}\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), "<?php\nrequire __DIR__ . '/broken.php';\necho 1;\n").unwrap();
    fs::write(
        dir.join("helper.php"),
        "<?php\nrequire __DIR__ . '/broken.php';\ncurl_init('https://example.com');\n",
    )
    .unwrap();
    fs::write(dir.join("broken.php"), "<?php function broken( {\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("scan held autoload ancestor");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("curl"), "held autoload ancestor must stay withheld: {stdout}");
    assert!(!stdout.contains("Declare first"), "{stdout}");

    let dir = root.join("descendant");
    fs::create_dir_all(&dir).unwrap();
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"helper.php\"]}}\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), "<?php\nrequire __DIR__ . '/broken.php';\necho 1;\n").unwrap();
    fs::write(
        dir.join("helper.php"),
        "<?php\nrequire __DIR__ . '/broken.php';\nrequire __DIR__ . '/healthy.php';\n",
    )
    .unwrap();
    fs::write(
        dir.join("healthy.php"),
        "<?php\nfunction healthy_finfo(): void { $f = finfo_open(); }\n",
    )
    .unwrap();
    fs::write(dir.join("broken.php"), "<?php function broken( {\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("scan held autoload descendant");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("libmagic"), "hoisted withheld declarations must stay inert: {stdout}");
    assert!(!stdout.contains("fileinfo requires"), "{stdout}");
    let _ = fs::remove_dir_all(&root);
}

/// Manifest filtering rewrites a forced `--with-*` row's message to the packages that remain,
/// and text/JSON/HTML agree on the filtered remediation.
#[test]
fn test_cli_scan_forced_package_message_filters_declared_packages() {
    let dir = make_cli_test_dir("elephc_cli_scan_forced_manifest_message");
    fs::write(
        dir.join("elephc.toml"),
        "[native]\nschema = 1\n[native.dependencies]\npcre2 = \"10.47\"\n",
    )
    .unwrap();
    fs::write(dir.join("elephc.lock"), "schema = 1\n").unwrap();
    fs::write(dir.join("main.php"), "<?php\necho 1;\n").unwrap();
    let scanned = elephc_root_command(&dir)
        .args([
            "scan",
            "--with-mbstring",
            "--json",
            "report.json",
            "--html",
            "report.html",
            "main.php",
        ])
        .output()
        .expect("scan forced package message");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("the build links the managed package(s): oniguruma"),
        "forced message must drop the declared pcre2: {stdout}"
    );
    assert!(!stdout.contains("pcre2, oniguruma"), "stale package list leaked: {stdout}");
    let json = fs::read_to_string(dir.join("report.json")).unwrap();
    assert!(json.contains("the build links the managed package(s): oniguruma"), "{json}");
    assert!(!json.contains("pcre2, oniguruma"), "{json}");
    let page = fs::read_to_string(dir.join("report.html")).unwrap();
    assert!(page.contains("the build links the managed package(s): oniguruma"), "{page}");
    assert!(!page.contains("pcre2, oniguruma"), "{page}");
    let _ = fs::remove_dir_all(&dir);
}

/// A declaration-only extern function probe needs no link package and builds/runs cleanly.
#[test]
fn test_cli_scan_extern_probe_is_link_inert() {
    let dir = make_cli_test_dir("elephc_cli_scan_extern_probe");
    fs::write(
        dir.join("main.php"),
        "<?php\nextern \"elephc_curl\" { function probe_only(): int; }\nvar_dump(function_exists('probe_only'));\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("scan extern probe");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stderr));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("package["), "extern probe must not demand a package: {stdout}");
    assert!(!stdout.contains("curl"), "extern probe must not demand curl: {stdout}");
    let built = elephc_root_command(&dir)
        .args(["build", "main.php"])
        .output()
        .expect("build extern probe");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let run = std::process::Command::new(dir.join("main")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "bool(true)\n");
    let _ = fs::remove_dir_all(&dir);
}

/// Live trait method bodies keep stub findings, while declaration-only trait initializers stay inert.
#[test]
fn test_cli_scan_trait_method_bodies_and_probe_initializers() {
    let dir = make_cli_test_dir("elephc_cli_scan_trait_runtime");
    fs::write(
        dir.join("live.php"),
        "<?php\ntrait T { public function run(): void { $this->distortImage(0, [], false); } }\nclass C extends Imagick { use T; }\n$c = new C();\n$c->run();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "live.php"])
        .output()
        .expect("scan live trait method");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Imagick::distortImage"), "{stdout}");

    fs::write(
        dir.join("probe.php"),
        "<?php\ntrait Probe { public $x = (new Imagick())->distortImage(0, [], false); }\necho trait_exists('Probe') ? \"y\\n\" : \"n\\n\";\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "probe.php"])
        .output()
        .expect("scan trait probe initializer");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stdout));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("Imagick"), "declaration-only trait initializer must be inert: {stdout}");
    let built = elephc_root_command(&dir)
        .args(["build", "probe.php"])
        .output()
        .expect("build trait probe initializer");
    assert!(built.status.success(), "{}", String::from_utf8_lossy(&built.stderr));
    let run = std::process::Command::new(dir.join("probe")).output().unwrap();
    assert_eq!(String::from_utf8_lossy(&run.stdout), "y\n");
    let _ = fs::remove_dir_all(&dir);
}

/// Trait-provided defaults clear only when every reachable call supplies them; a
/// declaration-only enum case initializer is stripped from the scan stub sweep like the build.
#[test]
fn test_cli_scan_trait_supplied_defaults_and_enum_case_initializer() {
    let dir = make_cli_test_dir("elephc_cli_scan_trait_defaults_enum_case");
    fs::write(
        dir.join("trait_ok.php"),
        "<?php\ntrait T { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } }\nclass C { use T; }\n$c = new C();\n$c->m(5);\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "trait_ok.php"])
        .output()
        .expect("scan trait supplied default");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stdout));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(!stdout.contains("stub["), "{stdout}");

    fs::write(
        dir.join("trait_omitted.php"),
        "<?php\ntrait T { public function m($x = (new Imagick())->distortImage(0, [], false)) { return 1; } }\nclass C { use T; }\n$c = new C();\n$c->m();\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "trait_omitted.php"])
        .output()
        .expect("scan trait omitted default");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(stdout.contains("Imagick::distortImage"), "{stdout}");

    fs::write(
        dir.join("enum_case.php"),
        "<?php\nenum E: string { case A = (new Imagick())->distortImage(0, [], false); }\necho enum_exists('E') ? \"yes\\n\" : \"no\\n\";\n",
    )
    .unwrap();
    let scanned = elephc_root_command(&dir)
        .args(["scan", "--fail-on=stub", "enum_case.php"])
        .output()
        .expect("scan enum case initializer");
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        !stdout.contains("stub[") && !stdout.contains("Imagick::distortImage"),
        "enum case initializer must be stripped from the stub sweep: {stdout}"
    );
    let _ = fs::remove_dir_all(&dir);
}


/// Nested includes of composer `autoload.files` entries are part of autoload provenance:
/// their statements count as autoloaded (not withheld), so package/prelude detection sees
/// them and the report closure counts stay consistent.
#[test]
fn test_cli_scan_autoload_nested_include_provenance() {
    let dir = make_cli_test_dir("elephc_cli_scan_autoload_nested_include");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"boot.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("boot.php"),
        "<?php\nrequire_once __DIR__ . '/helper.php';\n",
    )
    .unwrap();
    fs::write(
        dir.join("helper.php"),
        "<?php\nfunction helper_fn() { return curl_init('https://example.com'); }\n",
    )
    .unwrap();
    fs::write(dir.join("main.php"), "<?php\nhelper_fn();\n").unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php", "--json", "report.json"])
        .output()
        .expect("failed to scan nested autoload include");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stdout));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("3 files in the file closure \u{00b7} 3 scanned \u{00b7} 0 withheld"),
        "{stdout}"
    );
    assert!(stdout.contains("2 composer-autoloaded files analyzed"), "{stdout}");
    assert!(stdout.contains("package[autoload]"), "{stdout}");
    assert!(stdout.contains("curl_* requires the managed package(s): curl"), "{stdout}");
    assert!(!stdout.contains("analysis withheld"), "{stdout}");
    assert!(!stdout.contains("failed to parse"), "{stdout}");
    let report: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("report.json")).unwrap(),
    )
    .expect("valid scan JSON");
    assert_eq!(report["files"]["total"], 3);
    assert_eq!(report["files"]["autoloaded"], 2);
    assert_eq!(report["files"]["unscannable"], 0);

    let _ = fs::remove_dir_all(&dir);
}

/// Class files loaded by a user SPL autoload rule are autoload provenance even though no
/// PSR-4 mapping names them; their package/site findings stay attributed to autoload.
#[test]
fn test_cli_scan_autoload_spl_rule_class_provenance() {
    let dir = make_cli_test_dir("elephc_cli_scan_autoload_spl_rule");
    fs::create_dir_all(dir.join("lib")).unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\nspl_autoload_register(function ($name) {\n    require_once __DIR__ . '/lib/' . $name . '.php';\n});\n$f = new Foo();\n$f->go();\n",
    )
    .unwrap();
    fs::write(
        dir.join("lib/Foo.php"),
        "<?php\nclass Foo {\n    public function go() {\n        return \\curl_init('https://example.com');\n    }\n}\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php", "--json", "report.json"])
        .output()
        .expect("failed to scan SPL-rule autoload class");
    assert!(scanned.status.success(), "{}", String::from_utf8_lossy(&scanned.stdout));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("2 files in the file closure \u{00b7} 2 scanned \u{00b7} 0 withheld"),
        "{stdout}"
    );
    assert!(stdout.contains("1 composer-autoloaded file analyzed"), "{stdout}");
    assert!(stdout.contains("package[autoload]"), "{stdout}");
    assert!(stdout.contains("curl_* requires the managed package(s): curl"), "{stdout}");
    assert!(!stdout.contains("analysis withheld"), "{stdout}");
    let report: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.join("report.json")).unwrap(),
    )
    .expect("valid scan JSON");
    assert_eq!(report["files"]["total"], 2);
    assert_eq!(report["files"]["autoloaded"], 1);
    assert_eq!(report["files"]["unscannable"], 0);

    let _ = fs::remove_dir_all(&dir);
}

/// A withheld autoloaded file behind a broken include keeps its withhold classification and
/// declarations; alias validation must not reclassify it as a load failure or run dead alias code.
#[test]
fn test_cli_scan_withheld_autoload_alias_stays_withheld() {
    let dir = make_cli_test_dir("elephc_cli_scan_withheld_autoload_alias");
    fs::write(
        dir.join("composer.json"),
        "{\"autoload\":{\"files\":[\"a.php\"]}}\n",
    )
    .unwrap();
    fs::write(
        dir.join("a.php"),
        "<?php\nrequire __DIR__ . '/bad.php';\nclass_alias('Foo', 'Bar', false);\nfunction helper_from_a() { return 1; }\n",
    )
    .unwrap();
    fs::write(dir.join("bad.php"), "<?php function broken( {\n").unwrap();
    fs::write(
        dir.join("main.php"),
        "<?php\necho helper_from_a(), \"\\n\";\n",
    )
    .unwrap();

    let scanned = elephc_root_command(&dir)
        .args(["scan", "main.php"])
        .output()
        .expect("failed to scan withheld autoload alias");
    assert_eq!(scanned.status.code(), Some(2));
    let stdout = String::from_utf8_lossy(&scanned.stdout);
    assert!(
        stdout.contains("3 files in the file closure \u{00b7} 1 scanned \u{00b7} 2 withheld"),
        "{stdout}"
    );
    assert!(stdout.contains("analysis withheld"), "{stdout}");
    assert!(stdout.contains("failed to parse"), "{stdout}");
    assert!(
        !stdout.contains("class_alias() does not support autoload=false"),
        "dead alias code in a withheld file must stay inert: {stdout}"
    );
    assert!(!stdout.contains("failed to load"), "{stdout}");
    assert!(!stdout.contains("Undefined function: helper_from_a"), "{stdout}");

    let _ = fs::remove_dir_all(&dir);
}
